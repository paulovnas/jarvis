//! Optional Responses WebSocket transport. Local replay stays authoritative.
use super::{
    cancelled, protocol_error, stream_event, AgentError, Delta, Response, StreamOutput, MAX_EVENT,
    MAX_STREAM,
};
use crate::agent::telemetry;
use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use std::time::{Duration, Instant};
use tokio::{net::TcpStream, sync::watch};
use tokio_tungstenite::{
    connect_async_with_config,
    tungstenite::{client::IntoClientRequest, protocol::WebSocketConfig, Message},
    MaybeTlsStream, WebSocketStream,
};

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

struct Previous {
    request: Value,
    expected_input: Vec<Value>,
    response_id: String,
}

impl Previous {
    fn delta(&self, request: &Value) -> Option<Vec<Value>> {
        let input = request["input"].as_array()?;
        let mut previous = self.request.clone();
        let mut next = request.clone();
        previous.as_object_mut()?.remove("input");
        next.as_object_mut()?.remove("input");
        if previous != next || !input.starts_with(&self.expected_input) {
            return None;
        }
        Some(input[self.expected_input.len()..].to_vec())
    }
}

#[derive(Default)]
pub(super) struct Transport {
    socket: Option<Socket>,
    previous: Option<Previous>,
    identity: Option<(reqwest::Url, reqwest::header::HeaderMap)>,
    disabled: bool,
    telemetry: Option<(telemetry::TraceContext, telemetry::ProviderKind)>,
}

fn interrupted(phase: &str, cause: &str, close_code: Option<u16>) -> AgentError {
    let close = close_code
        .map(|code| format!(", close {code}"))
        .unwrap_or_default();
    let mut error = AgentError::new("provider_transport_interrupted", &format!(
        "A conexão incremental foi interrompida ({phase}: {cause}{close}). O progresso confirmado foi preservado."
    ));
    // Never retain raw socket errors or peer-supplied close reasons (may contain secrets).
    error.tool_result = Some(
        serde_json::json!({
            "code": error.code, "phase": phase, "cause": cause, "closeCode": close_code,
        })
        .to_string(),
    );
    error
}

impl Transport {
    pub(super) fn set_trace(
        &mut self,
        trace: telemetry::TraceContext,
        provider: telemetry::ProviderKind,
    ) {
        self.telemetry = Some((trace, provider));
    }

    pub(super) fn retained_bytes(&self) -> u64 {
        self.previous.as_ref().map_or(0, |previous| {
            telemetry::serialized_bytes(&previous.request)
                + telemetry::serialized_bytes(&previous.expected_input)
        })
    }

    fn reset(&mut self) {
        self.socket = None;
        self.previous = None;
        self.identity = None;
    }

    /// None means no inference was accepted: the caller can safely use HTTP.
    pub(super) async fn attempt(
        &mut self,
        request: reqwest::Request,
        mut signal: watch::Receiver<bool>,
        on_delta: &mut impl FnMut(Delta) -> Result<(), AgentError>,
    ) -> Result<Option<Response>, AgentError> {
        if self.disabled {
            return Ok(None);
        }
        let identity = (request.url().clone(), request.headers().clone());
        if self
            .identity
            .as_ref()
            .is_some_and(|previous| previous != &identity)
        {
            self.reset();
        }
        let body: Value = serde_json::from_slice(
            request
                .body()
                .and_then(|body| body.as_bytes())
                .ok_or_else(protocol_error)?,
        )
        .map_err(|_| protocol_error())?;
        let delta = self
            .previous
            .as_ref()
            .and_then(|previous| previous.delta(&body));
        if self.previous.is_some() && delta.is_none() {
            self.reset();
        }
        if self.socket.is_none() {
            let mut url = request.url().clone();
            let scheme = if url.scheme() == "https" { "wss" } else { "ws" };
            url.set_scheme(scheme).map_err(|_| protocol_error())?;
            let mut upgrade = url
                .as_str()
                .into_client_request()
                .map_err(|_| protocol_error())?;
            for (name, value) in request.headers() {
                if !matches!(
                    name.as_str(),
                    "content-length"
                        | "content-type"
                        | "accept"
                        | "host"
                        | "connection"
                        | "upgrade"
                ) {
                    upgrade.headers_mut().insert(name.clone(), value.clone());
                }
            }
            upgrade.headers_mut().insert(
                "OpenAI-Beta",
                "responses_websockets=2026-02-06"
                    .parse()
                    .map_err(|_| protocol_error())?,
            );
            let config = WebSocketConfig::default()
                .max_message_size(Some(MAX_EVENT))
                .max_frame_size(Some(MAX_EVENT));
            let connected = tokio::select! {
                _ = cancelled(&mut signal) => return Err(AgentError::cancelled()),
                result = tokio::time::timeout(Duration::from_secs(8), connect_async_with_config(upgrade, Some(config), true)) => result,
            };
            match connected {
                Ok(Ok((socket, _))) => {
                    self.socket = Some(socket);
                    self.identity = Some(identity);
                }
                _ => {
                    self.disabled = true;
                    self.reset();
                    return Ok(None);
                }
            }
        }
        let mut payload = body.clone();
        payload["type"] = "response.create".into();
        // Responses WebSockets v2 uses the same create fields, including store=false.
        if let (Some(previous), Some(delta)) = (&self.previous, delta) {
            payload["previous_response_id"] = previous.response_id.clone().into();
            payload["input"] = delta.into();
        }
        let model_id = telemetry::model_id(payload["model"].as_str().unwrap_or_default());
        let payload_text = payload.to_string();
        if let Some((trace, provider)) = &self.telemetry {
            telemetry::record(
                trace,
                telemetry::Event::ProviderRequest {
                    provider: *provider,
                    model_id: model_id.clone(),
                    attempt: 1,
                    input_items: payload["input"]
                        .as_array()
                        .map_or(0, |input| input.len() as u64),
                    input_bytes: payload_text.len() as u64,
                    advertised_tools: payload["tools"]
                        .as_array()
                        .map_or(0, |tools| tools.len() as u64),
                },
            );
        }
        let started = Instant::now();
        let mut generation = super::super::generation::Clock::new(started);
        let mut first_event_ms = None;
        let socket = self.socket.as_mut().ok_or_else(protocol_error)?;
        let sent = tokio::select! {
            _ = cancelled(&mut signal) => Err(AgentError::cancelled()),
            result = tokio::time::timeout(Duration::from_secs(15), socket.send(Message::Text(payload_text.into()))) => result.map_err(|_| interrupted("send", "timeout", None)).and_then(|result| result.map_err(|_| interrupted("send", "io", None))),
        };
        let result = match sent {
            Ok(()) => {
                self.receive(body, &mut signal, &mut |delta| {
                    let changed = generation.observe(&delta);
                    if first_event_ms.is_none()
                        && matches!(delta, Delta::Text(_) | Delta::Summary(_))
                    {
                        first_event_ms = Some(started.elapsed().as_millis() as u64);
                    }
                    on_delta(delta)?;
                    if changed {
                        if let Some(metrics) = generation.snapshot(Instant::now()) {
                            on_delta(Delta::Generation(metrics))?;
                        }
                    }
                    Ok(())
                })
                .await
            }
            Err(error) => Err(error),
        };
        if let Ok(Some(response)) = &result {
            generation.complete_response(response);
            if let Some(metrics) = generation.snapshot(Instant::now()) {
                on_delta(Delta::Generation(metrics))?;
            }
        }
        if let Some((trace, provider)) = &self.telemetry {
            let failure = result.as_ref().err();
            let usage = result
                .as_ref()
                .ok()
                .and_then(Option::as_ref)
                .and_then(|response| response.usage.as_ref());
            telemetry::record(
                trace,
                telemetry::Event::ProviderResponse {
                    provider: *provider,
                    model_id,
                    attempt: 1,
                    outcome: telemetry::outcome(failure, matches!(result, Ok(None))),
                    duration_ms: started.elapsed().as_millis() as u64,
                    first_event_ms,
                    input_tokens: usage.map(|usage| usage.input_tokens),
                    output_tokens: usage.map(|usage| usage.output_tokens),
                    cache_read_tokens: usage.and_then(|usage| usage.cache_read_tokens),
                    cache_write_tokens: usage.and_then(|usage| usage.cache_write_tokens),
                    failure: failure.map(telemetry::failure_class),
                },
            );
        }
        if result.is_err() || matches!(result, Ok(None)) {
            self.disabled = true;
            self.reset();
        }
        result
    }

    async fn receive(
        &mut self,
        request: Value,
        signal: &mut watch::Receiver<bool>,
        on_delta: &mut impl FnMut(Delta) -> Result<(), AgentError>,
    ) -> Result<Option<Response>, AgentError> {
        let socket = self.socket.as_mut().ok_or_else(protocol_error)?;
        let mut output = StreamOutput::default();
        let mut accepted = false;
        let mut size = 0;
        loop {
            let frame = tokio::select! {
                _ = cancelled(signal) => return Err(AgentError::cancelled()),
                result = tokio::time::timeout(Duration::from_secs(120), socket.next()) => result.map_err(|_| interrupted("receive", "timeout", None))?.ok_or_else(|| interrupted("receive", "eof", None))?.map_err(|_| interrupted("receive", "io", None))?,
            };
            let text = match frame {
                Message::Text(text) => text,
                Message::Ping(_) | Message::Pong(_) => {
                    tokio::select! {
                        _ = cancelled(signal) => return Err(AgentError::cancelled()),
                        result = tokio::time::timeout(Duration::from_secs(15), socket.flush()) => {
                            result.map_err(|_| interrupted("pong", "timeout", None))?.map_err(|_| interrupted("pong", "io", None))?;
                        }
                    }
                    continue;
                }
                Message::Close(frame) => {
                    return Err(interrupted(
                        "receive",
                        "close",
                        frame.map(|frame| u16::from(frame.code)),
                    ))
                }
                _ => return Err(protocol_error()),
            };
            size += text.len();
            if size > MAX_STREAM {
                return Err(protocol_error());
            }
            let event: Value = serde_json::from_str(&text).map_err(|_| protocol_error())?;
            if !accepted && event["type"] == "error" {
                let error = super::event_failure(&event);
                let rejected_request = error.code == "provider_request"
                    && super::upstream_code(&event).as_deref() != Some("invalid_prompt")
                    && error
                        .provider_metadata
                        .as_ref()
                        .is_some_and(|metadata| metadata.http_status == Some(400));
                if rejected_request
                    || super::upstream_code(&event).is_some_and(|code| {
                        matches!(
                            code.as_str(),
                            "previous_response_not_found"
                                | "websocket_not_supported"
                                | "unsupported_websocket"
                        )
                    })
                {
                    // No inference was accepted. Try the authoritative full input
                    // over HTTP once; attempt disables this socket for later steps.
                    if let Some((_, provider)) = &self.telemetry {
                        let label = match provider {
                            telemetry::ProviderKind::OpenAiCodex => "openai_codex",
                            telemetry::ProviderKind::Custom => "custom",
                            telemetry::ProviderKind::Antigravity => "antigravity",
                            telemetry::ProviderKind::ClaudeCode => "claude_code",
                            telemetry::ProviderKind::Unavailable => "unavailable",
                        };
                        crate::diagnostics::record_provider_failure(
                            label,
                            request["prompt_cache_key"]
                                .as_str()
                                .unwrap_or("incremental"),
                            &error.code,
                            error.provider_metadata.as_deref(),
                        );
                    }
                    return Ok(None);
                }
            }
            accepted = true;
            if let Some(response) = stream_event(&mut output, &event, on_delta)? {
                self.previous = event["response"]["id"]
                    .as_str()
                    .filter(|id| !id.is_empty())
                    .map(|id| {
                        let mut expected_input =
                            request["input"].as_array().cloned().unwrap_or_default();
                        expected_input.extend(response.output.clone());
                        Previous {
                            request,
                            expected_input,
                            response_id: id.to_owned(),
                        }
                    });
                return Ok(Some(response));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tokio::net::TcpListener;
    use tokio_tungstenite::accept_async;

    fn body() -> Value {
        json!({"model":"test","instructions":"Be precise","input":[{"role":"user","content":"x".repeat(4000)}],"store":false,"stream":true,"tools":[]})
    }
    fn request(port: u16, body: &Value) -> reqwest::Request {
        reqwest::Client::new()
            .post(format!("http://127.0.0.1:{port}/responses"))
            .json(body)
            .build()
            .unwrap()
    }
    fn done(id: &str) -> Value {
        json!({"type":"response.completed","response":{"id":id,"status":"completed","output":[{"type":"message","role":"assistant","content":[{"type":"output_text","text":"OK"}]}]}})
    }

    #[tokio::test]
    async fn shared_fast_request_preserves_priority_and_routing_over_websocket() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let mut options = crate::agent::tests::options(crate::agent::ApprovalMode::Yolo);
        options.service_tier = Some(crate::agent::workflow::settings::ServiceTier::Priority);
        let model = serde_json::from_value(json!({
            "id":options.model, "name":"Model", "reasoningLevels":[],
            "defaultReasoningLevel":null, "supportsFast":true
        }))
        .unwrap();
        let mut credential = crate::openai_codex::CodexCredential::new(
            "fixture",
            "",
            i64::MAX,
            "account",
            None,
            None,
        );
        credential.inference_model = Some(model);
        let capabilities =
            super::super::ModelCapabilities::resolve_for_options(&credential, &options);
        let body = super::super::request_body(
            &options,
            &capabilities,
            "Instructions",
            vec![],
            vec![],
            "session",
        );
        let expected_hint = format!("model={};tier=priority", options.model);
        let server = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            #[allow(clippy::result_large_err)]
            // tungstenite fixes the callback error to an HTTP response.
            let verify =
                move |request: &tokio_tungstenite::tungstenite::handshake::server::Request,
                      response| {
                    assert_eq!(request.headers()["x-codex-routing-hint"], expected_hint);
                    Ok(response)
                };
            let mut socket = tokio_tungstenite::accept_hdr_async(tcp, verify)
                .await
                .unwrap();
            let frame: Value =
                serde_json::from_str(&socket.next().await.unwrap().unwrap().into_text().unwrap())
                    .unwrap();
            assert_eq!(frame["type"], "response.create");
            assert_eq!(frame["service_tier"], "priority");
            socket
                .send(Message::Text(done("fast-response").to_string().into()))
                .await
                .unwrap();
        });
        let mut request = super::super::authenticated_request(
            &credential,
            "session",
            &body,
            Duration::from_secs(5),
        )
        .unwrap()
        .build()
        .unwrap();
        *request.url_mut() = format!("http://127.0.0.1:{port}/responses")
            .parse()
            .unwrap();
        let (_tx, signal) = watch::channel(false);
        let result = Transport::default()
            .attempt(request, signal, &mut |_| Ok(()))
            .await
            .unwrap();
        assert_eq!(result.unwrap().text, "OK");
        server.await.unwrap();
    }

    #[tokio::test]
    async fn reuses_connection_and_only_sends_new_input_after_a_verified_prefix() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut socket = accept_async(tcp).await.unwrap();
            let first = socket.next().await.unwrap().unwrap().into_text().unwrap();
            socket
                .send(Message::Text(done("r1").to_string().into()))
                .await
                .unwrap();
            let second = socket.next().await.unwrap().unwrap().into_text().unwrap();
            socket
                .send(Message::Text(done("r2").to_string().into()))
                .await
                .unwrap();
            (first, second)
        });
        let (_tx, rx) = watch::channel(false);
        let mut transport = Transport::default();
        let mut next = body();
        let first = transport
            .attempt(request(port, &next), rx.clone(), &mut |_| Ok(()))
            .await
            .unwrap()
            .unwrap();
        next["input"].as_array_mut().unwrap().extend(first.output);
        next["input"]
            .as_array_mut()
            .unwrap()
            .push(json!({"role":"user","content":"continue"}));
        transport
            .attempt(request(port, &next), rx, &mut |_| Ok(()))
            .await
            .unwrap()
            .unwrap();
        let (first, second) = server.await.unwrap();
        let value: Value = serde_json::from_str(&second).unwrap();
        assert_eq!(value["previous_response_id"], "r1");
        assert_eq!(value["input"].as_array().unwrap().len(), 1);
        assert_eq!(value["store"], false);
        assert!(second.len() < first.len() / 4);
    }

    #[test]
    fn turning_fast_off_invalidates_prior_response_chain() {
        let mut fast = body();
        fast["service_tier"] = json!("priority");
        let previous = Previous {
            request: fast.clone(),
            expected_input: fast["input"].as_array().unwrap().clone(),
            response_id: "fast-response".into(),
        };
        assert!(previous.delta(&fast).is_some());
        fast.as_object_mut().unwrap().remove("service_tier");
        assert!(previous.delta(&fast).is_none());
    }

    #[tokio::test]
    async fn changed_authentication_headers_reset_an_open_socket_and_response_chain() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let mut sockets = Vec::new();
            let mut requests = Vec::new();
            for id in ["first", "second"] {
                let mut socket = accept_async(listener.accept().await.unwrap().0)
                    .await
                    .unwrap();
                requests.push(
                    serde_json::from_str::<Value>(
                        &socket.next().await.unwrap().unwrap().into_text().unwrap(),
                    )
                    .unwrap(),
                );
                socket
                    .send(Message::Text(done(id).to_string().into()))
                    .await
                    .unwrap();
                sockets.push(socket);
            }
            requests
        });
        let (_cancel, signal) = watch::channel(false);
        let mut transport = Transport::default();
        let mut next = body();
        let first = transport
            .attempt(request(port, &next), signal.clone(), &mut |_| Ok(()))
            .await
            .unwrap()
            .unwrap();
        next["input"].as_array_mut().unwrap().extend(first.output);
        next["input"]
            .as_array_mut()
            .unwrap()
            .push(json!({"role":"user","content":"next"}));
        let mut request = request(port, &next);
        request.headers_mut().insert(
            reqwest::header::AUTHORIZATION,
            "Bearer rotated-fixture".parse().unwrap(),
        );
        tokio::time::timeout(
            Duration::from_secs(3),
            transport.attempt(request, signal, &mut |_| Ok(())),
        )
        .await
        .unwrap()
        .unwrap()
        .unwrap();
        let requests = server.await.unwrap();
        assert!(requests[1].get("previous_response_id").is_none());
        assert_eq!(requests[1]["input"].as_array().unwrap().len(), 3);
    }

    #[test]
    fn compaction_model_and_catalog_changes_invalidate_incremental_state() {
        let original = body();
        let previous = Previous {
            request: original.clone(),
            expected_input: original["input"].as_array().unwrap().clone(),
            response_id: "id".into(),
        };
        for (field, value) in [
            ("model", json!("other")),
            ("tools", json!([{"name":"new_tool"}])),
            ("instructions", json!("new instructions")),
            ("input", json!([])),
            ("service_tier", json!("priority")),
        ] {
            let mut changed = original.clone();
            changed[field] = value;
            assert!(previous.delta(&changed).is_none(), "{field}");
        }
    }

    #[tokio::test]
    async fn secure_handshake_failure_returns_to_http_without_panicking() {
        use tokio::io::AsyncWriteExt;
        crate::initialize_tls();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (mut tcp, _) = listener.accept().await.unwrap();
            let _ = tcp.write_all(b"not a TLS server").await;
        });
        let mut request = request(port, &body());
        request.url_mut().set_scheme("https").unwrap();
        let (_tx, signal) = watch::channel(false);
        let mut transport = Transport::default();
        assert!(transport
            .attempt(request, signal, &mut |_| Ok(()))
            .await
            .unwrap()
            .is_none());
        assert!(transport.disabled);
        server.await.unwrap();
    }

    #[tokio::test]
    async fn cancellation_interrupts_a_stalled_secure_handshake() {
        use tokio::io::AsyncReadExt;
        crate::initialize_tls();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (cancel, signal) = watch::channel(false);
        let server = tokio::spawn(async move {
            let (mut tcp, _) = listener.accept().await.unwrap();
            let mut hello = [0; 4096];
            assert!(tcp.read(&mut hello).await.unwrap() > 0);
            cancel.send_replace(true);
            // Keep the peer connected so only cancellation can end the handshake.
            cancel.closed().await;
        });
        let mut request = request(port, &body());
        request.url_mut().set_scheme("https").unwrap();
        let mut transport = Transport::default();
        let result = tokio::time::timeout(
            Duration::from_secs(1),
            transport.attempt(request, signal, &mut |_| Ok(())),
        )
        .await
        .expect("stop must not wait for the handshake timeout");
        assert_eq!(result.unwrap_err().code, "cancelled");
        server.await.unwrap();
    }

    #[tokio::test]
    async fn handshake_rejection_falls_back_without_submitting_an_inference() {
        use tokio::io::AsyncWriteExt;
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (mut tcp, _) = listener.accept().await.unwrap();
            tcp.write_all(
                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            )
            .await
            .unwrap();
        });
        let (_tx, rx) = watch::channel(false);
        let mut transport = Transport::default();
        assert!(transport
            .attempt(request(port, &body()), rx, &mut |_| Ok(()))
            .await
            .unwrap()
            .is_none());
        assert!(transport.disabled);
        server.await.unwrap();
    }

    async fn http_fallback_keeps_full_replay(interrupted: Option<bool>, rejection: Option<Value>) {
        use crate::agent::{context_manager::StepContext, tests, ApprovalMode};
        use crate::openai_codex::{custom::Config, CodexCredential, ProviderModel};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let mut methods = Vec::new();
            for index in 0..3 {
                let (mut socket, _) = listener.accept().await.unwrap();
                if index == 0 && (interrupted.is_some() || rejection.is_some()) {
                    let mut socket = accept_async(socket).await.unwrap();
                    let _ = socket.next().await.unwrap().unwrap();
                    if let Some(error) = &rejection {
                        socket
                            .send(Message::Text(error.to_string().into()))
                            .await
                            .unwrap();
                    } else if interrupted == Some(true) {
                        socket.send(Message::Text(json!({
                            "type":"response.created", "response":{"id":"accepted","status":"in_progress"}
                        }).to_string().into())).await.unwrap();
                        socket
                            .send(Message::Text(
                                json!({
                                    "type":"response.output_text.delta","delta":"Provisional text"
                                })
                                .to_string()
                                .into(),
                            ))
                            .await
                            .unwrap();
                    }
                    socket.close(None).await.unwrap();
                    methods.push("GET".to_owned());
                    continue;
                }
                let mut bytes = Vec::new();
                let header_end = loop {
                    let mut chunk = [0; 4096];
                    let count = socket.read(&mut chunk).await.unwrap();
                    assert!(count > 0);
                    bytes.extend_from_slice(&chunk[..count]);
                    if let Some(end) = bytes.windows(4).position(|window| window == b"\r\n\r\n") {
                        break end + 4;
                    }
                };
                let headers = String::from_utf8(bytes[..header_end].to_vec()).unwrap();
                let method = headers.split_whitespace().next().unwrap().to_owned();
                methods.push(method.clone());
                if index == 0 {
                    assert_eq!(method, "GET");
                    socket.write_all(b"HTTP/1.1 426 Upgrade Required\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await.unwrap();
                } else {
                    assert_eq!(method, "POST");
                    let length: usize = headers
                        .lines()
                        .find_map(|line| {
                            line.to_lowercase()
                                .strip_prefix("content-length:")
                                .map(|value| value.trim().parse().unwrap())
                        })
                        .unwrap();
                    while bytes.len() < header_end + length {
                        let mut chunk = [0; 4096];
                        let count = socket.read(&mut chunk).await.unwrap();
                        assert!(count > 0);
                        bytes.extend_from_slice(&chunk[..count]);
                    }
                    let body: Value =
                        serde_json::from_slice(&bytes[header_end..header_end + length]).unwrap();
                    assert_eq!(body["store"], false);
                    assert!(body.get("previous_response_id").is_none());
                    assert!(body["input"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|item| item["role"] == "user"));
                    assert_eq!(
                        body["input"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .filter(|item| {
                                item["type"] == "function_call_output"
                                    && item["call_id"] == "already-written"
                                    && item["output"] == "File updated successfully"
                            })
                            .count(),
                        1,
                        "the confirmed prior mutation must be replayed as a receipt"
                    );
                    let sse = format!("data: {}\n\n", done("http-response"));
                    socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{sse}", sse.len()).as_bytes()).await.unwrap();
                }
            }
            methods
        });
        let config: Config = serde_json::from_value(json!({
            "baseUrl":format!("http://127.0.0.1:{port}"),"protocol":"openai-responses","authMode":"bearer","tokenField":"max_tokens",
            "models":[{"id":"model","name":"Model","contextWindow":64000,"maxOutputTokens":4000,"supportsImages":false,"supportsTools":true,"reasoning":"none","reasoningLevels":[],"defaultReasoningLevel":null,"thinkingBudget":null}]
        })).unwrap();
        let mut credential = CodexCredential::new("synthetic-token", "", 0, "account", None, None);
        credential.custom = Some(config);
        let model = ProviderModel {
            supports_fast: false,
            id: "model".into(),
            name: "Model".into(),
            reasoning_levels: vec![],
            default_reasoning_level: None,
            context_window: Some(64000),
            multi_agent_reasoning_effort: None,
        };
        let provider = super::super::TurnSession::new(
            credential,
            &model,
            "session".into(),
            telemetry::TraceContext::new("fixture", "turn"),
            &super::super::TransportPool::default(),
        )
        .unwrap();
        let fixture = tests::Fixture::new();
        let session = tests::session(&fixture);
        let options = tests::options(ApprovalMode::Yolo);
        session
            .reserve("Return OK".into(), options.clone())
            .unwrap();
        session.update(true, |data| {
            data.turns.last_mut().unwrap().wire.extend([
                json!({"type":"function_call","call_id":"already-written","name":"write","arguments":"{\"path\":\"file.txt\",\"content\":\"done\"}"}),
                json!({"type":"function_call_output","call_id":"already-written","output":"File updated successfully"}),
            ]);
        }).unwrap();
        let step = StepContext::capture(
            &session,
            &options,
            "Be concise",
            &[json!({"type":"function","name":"write","parameters":{"type":"object","properties":{}}})],
            provider.capabilities(),
        )
        .unwrap();
        let (_cancel, signal) = watch::channel(false);
        for _ in 0..2 {
            let mut visible = String::new();
            let mut retrying = false;
            let result = provider
                .stream(&step, signal.clone(), |delta| {
                    match delta {
                        Delta::Text(text) => visible.push_str(&text),
                        Delta::Reset => visible.clear(),
                        Delta::Retry(status) => retrying = status.is_some(),
                        _ => {}
                    }
                    Ok(())
                })
                .await
                .unwrap();
            assert_eq!(result.text, "OK");
            assert!(!visible.contains("Provisional text"));
            assert!(!retrying);
        }
        assert_eq!(server.await.unwrap(), ["GET", "POST", "POST"]);
    }

    #[tokio::test]
    async fn default_transport_falls_back_with_full_replay_when_upgrade_is_rejected() {
        http_fallback_keeps_full_replay(None, None).await;
    }

    #[tokio::test]
    async fn closed_socket_before_response_falls_back_with_confirmed_receipts() {
        http_fallback_keeps_full_replay(Some(false), None).await;
    }

    #[tokio::test]
    async fn partial_response_falls_back_without_duplicate_text_or_losing_receipts() {
        http_fallback_keeps_full_replay(Some(true), None).await;
    }

    #[tokio::test]
    async fn rejected_initial_request_falls_back_once_with_confirmed_receipts() {
        http_fallback_keeps_full_replay(
            None,
            Some(json!({"type":"error","error":{"code":"invalid_request","message":"private upstream detail"}})),
        ).await;
    }

    #[tokio::test]
    async fn request_fallback_excludes_accepted_responses_and_other_failure_classes() {
        for (first_event, code, message, expected) in [
            (
                Some("response.created"),
                "invalid_request",
                "private",
                "provider_request",
            ),
            (
                Some("response.output_text.delta"),
                "invalid_request",
                "private",
                "provider_request",
            ),
            (None, "authentication_error", "private", "provider_auth"),
            (None, "rate_limit_exceeded", "private", "provider_limit"),
            (
                None,
                "invalid_request",
                "maximum context length",
                "context_overflow",
            ),
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let server = tokio::spawn(async move {
                let (tcp, _) = listener.accept().await.unwrap();
                let mut socket = accept_async(tcp).await.unwrap();
                let _ = socket.next().await.unwrap().unwrap();
                if let Some(kind) = first_event {
                    socket.send(Message::Text(json!({
                        "type":kind,"response":{"id":"accepted","status":"in_progress"},"delta":"partial text"
                    }).to_string().into())).await.unwrap();
                }
                socket
                    .send(Message::Text(
                        json!({
                            "type":"error","status":400,"error":{"code":code,"message":message}
                        })
                        .to_string()
                        .into(),
                    ))
                    .await
                    .unwrap();
            });
            let (_tx, signal) = watch::channel(false);
            let mut transport = Transport::default();
            let error = transport
                .attempt(request(port, &body()), signal, &mut |_| Ok(()))
                .await
                .unwrap_err();
            assert_eq!(error.code, expected);
            assert!(!error.message.contains("private"));
            assert!(transport.disabled);
            server.await.unwrap();
        }
    }

    #[tokio::test]
    async fn interrupted_socket_preserves_deltas_and_reports_a_sanitized_cause() {
        use tokio_tungstenite::tungstenite::protocol::{frame::coding::CloseCode, CloseFrame};
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut socket = accept_async(tcp).await.unwrap();
            let _ = socket.next().await;
            socket
                .send(Message::Text(
                    json!({"type":"response.output_text.delta","delta":"partial"})
                        .to_string()
                        .into(),
                ))
                .await
                .unwrap();
            socket
                .close(Some(CloseFrame {
                    code: CloseCode::Away,
                    reason: "do-not-retain-peer-secret".into(),
                }))
                .await
                .unwrap();
        });
        let (_tx, rx) = watch::channel(false);
        let mut transport = Transport::default();
        let mut text = String::new();
        let error = transport
            .attempt(request(port, &body()), rx, &mut |delta| {
                if let Delta::Text(part) = delta {
                    text.push_str(&part);
                }
                Ok(())
            })
            .await
            .unwrap_err();
        assert_eq!(error.code, "provider_transport_interrupted");
        let detail: Value = serde_json::from_str(error.tool_result.as_deref().unwrap()).unwrap();
        assert_eq!(detail["phase"], "receive");
        assert_eq!(detail["cause"], "close");
        assert_eq!(detail["closeCode"], 1001);
        assert!(!error.message.contains("do-not-retain-peer-secret"));
        assert!(!detail.to_string().contains("do-not-retain-peer-secret"));
        assert_eq!(text, "partial");
        assert!(transport.previous.is_none());
        server.await.unwrap();
    }
}
