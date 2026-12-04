use super::*;
use crate::agent::{
    evaluation::{assert_runtime_report, RuntimeReport},
    ApprovalMode, Mode,
};
use crate::openai_codex::custom::Protocol;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::thread::JoinHandle;

#[test]
fn incomplete_inference_is_retryable_but_output_limits_and_refusals_are_not() {
    assert!(retryable(&AgentError::new(
        "provider_incomplete",
        "MALFORMED_FUNCTION_CALL"
    )));
    for code in [
        "provider_output_limit",
        "provider_blocked",
        "cancelled",
        "context_overflow",
    ] {
        assert!(!retryable(&AgentError::new(
            code,
            "No identical request retry"
        )));
    }
}

#[test]
fn local_projection_failures_do_not_repeat_the_same_request() {
    use crate::diagnostics::{ProviderMetadata, ProviderProtocolReason};

    let mut error = AgentError::new("provider_protocol", "Invalid request projection");
    let mut metadata = ProviderMetadata::new(None, None, None);
    metadata.protocol_reason = Some(ProviderProtocolReason::RequestProjection);
    error.provider_metadata = Some(Box::new(metadata));
    assert!(!retryable(&error));

    error.provider_metadata.as_mut().unwrap().protocol_reason =
        Some(ProviderProtocolReason::InvalidSse);
    assert!(retryable(&error));
}

#[test]
fn antigravity_timeouts_allow_one_retry_while_other_failures_keep_the_shared_budget() {
    let mut antigravity = CodexCredential::new("synthetic-key", "", i64::MAX, "", None, None);
    antigravity.project_id = Some("synthetic-project".into());
    let codex = CodexCredential::new("synthetic-key", "", i64::MAX, "", None, None);
    let custom = credential("http://127.0.0.1:1".into(), Protocol::OpenaiCompletions);
    let timeout = AgentError::new("provider_timeout", "Buffered tool generation stalled");

    let attempts: Vec<_> = (0..=MAX_RETRIES)
        .take_while(|retries| *retries <= retry_limit(&antigravity, Some(&timeout)))
        .collect();
    assert_eq!(
        attempts,
        vec![0, 1],
        "Only two inference requests may stall"
    );
    for other_provider in [&codex, &custom] {
        assert_eq!(retry_limit(other_provider, Some(&timeout)), MAX_RETRIES);
    }
    for code in [
        "provider_network",
        "provider_unavailable",
        "provider_limit",
        "provider_protocol",
        "provider_incomplete",
        "provider_failed",
    ] {
        let error = AgentError::new(code, "Transient inference failure");
        assert_eq!(retry_limit(&antigravity, Some(&error)), MAX_RETRIES);
    }
    assert!(
        2 > retry_limit(&antigravity, Some(&timeout)),
        "Earlier failures must count toward timeout exhaustion"
    );
}

fn options() -> TurnOptions {
    TurnOptions {
        service_tier: None,
        executor: crate::claude::Executor::Jarvis,
        account: "synthetic".into(),
        model: "test-model".into(),
        reasoning: None,
        mode: Mode::Build,
        workflow: None,
        custom_workflow_id: None,
        custom_agent_id: None,
        approval_mode: ApprovalMode::Yolo,
        manual_validation: false,
        automatic_publication: None,
        model_selection: None,
    }
}

fn credential(url: String, protocol: Protocol) -> CodexCredential {
    let mut credential = CodexCredential::new("synthetic-key", "", i64::MAX, "", None, None);
    credential.custom = Some(serde_json::from_value(json!({
        "baseUrl":url,"protocol":protocol,"authMode":"bearer","tokenField":"max_tokens",
        "models":[{"id":"test-model","name":"Test","contextWindow":128000,"maxOutputTokens":4096,
            "supportsImages":false,"supportsTools":true,"reasoning":"none","reasoningLevels":[],
            "defaultReasoningLevel":null,"thinkingBudget":null}]
    })).unwrap());
    credential
}

fn sse(events: &[Value]) -> String {
    events
        .iter()
        .map(|event| format!("data: {event}\n\n"))
        .collect()
}

fn complete(protocol: Protocol) -> String {
    match protocol {
        Protocol::OpenaiCompletions => {
            sse(&[
                json!({"choices":[{"index":0,"delta":{"content":"Concluído"},"finish_reason":null}]}),
                json!({"choices":[{"index":0,"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":10,"completion_tokens":4}}),
            ]) + "data: [DONE]\n\n"
        }
        Protocol::OpenaiResponses => sse(&[
            json!({"type":"response.output_text.delta","delta":"Concluído"}),
            json!({"type":"response.completed","response":{"status":"completed","usage":{"input_tokens":10,"output_tokens":4},"output":[
                {"type":"message","role":"assistant","content":[{"type":"output_text","text":"Concluído"}]}
            ]}}),
        ]),
        Protocol::AnthropicMessages => sse(&[
            json!({"type":"message_start","message":{"usage":{"input_tokens":10}}}),
            json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Concluído"}}),
            json!({"type":"content_block_stop","index":0}),
            json!({"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":4}}),
            json!({"type":"message_stop"}),
        ]),
    }
}

// Each scripted response consumes one complete request. Bounded reads and accepts
// ensure a broken retry implementation fails the test instead of hanging it.
fn server(replies: Vec<(u16, String)>) -> (String, JoinHandle<Vec<Value>>) {
    server_with_headers(
        replies
            .into_iter()
            .map(|(status, body)| (status, "", body))
            .collect(),
        &[],
    )
}

fn server_with_headers(
    replies: Vec<(u16, &'static str, String)>,
    expected_auth: &'static [&'static str],
) -> (String, JoinHandle<Vec<Value>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let worker = std::thread::spawn(move || {
        let mut requests = vec![];
        for (status, extra, body) in replies {
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            let mut stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        assert!(
                            std::time::Instant::now() < deadline,
                            "Expected another inference request"
                        );
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    Err(error) => panic!("{error}"),
                }
            };
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut bytes = vec![];
            let (offset, length) = loop {
                let mut chunk = [0; 4096];
                let count = stream.read(&mut chunk).unwrap();
                assert!(count > 0);
                bytes.extend_from_slice(&chunk[..count]);
                if let Some(end) = bytes.windows(4).position(|part| part == b"\r\n\r\n") {
                    let headers = String::from_utf8_lossy(&bytes[..end]).to_lowercase();
                    if let Some(value) = expected_auth.get(requests.len()) {
                        assert!(headers.lines().any(|line| line == *value));
                    }
                    let length = headers
                        .lines()
                        .find_map(|line| line.strip_prefix("content-length:"))
                        .unwrap()
                        .trim()
                        .parse::<usize>()
                        .unwrap();
                    break (end + 4, length);
                }
            };
            while bytes.len() < offset + length {
                let mut chunk = [0; 4096];
                let count = stream.read(&mut chunk).unwrap();
                assert!(count > 0);
                bytes.extend_from_slice(&chunk[..count]);
            }
            requests.push(serde_json::from_slice(&bytes[offset..offset + length]).unwrap());
            if status != 0 {
                write!(stream, "HTTP/1.1 {status} Test\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n{extra}\r\n{body}", body.len()).unwrap();
            }
        }
        requests
    });
    (url, worker)
}

#[test]
fn server_wait_supports_http_dates_and_milliseconds_with_a_bound() {
    let now = std::time::UNIX_EPOCH + Duration::from_secs(784_111_775);
    assert_eq!(
        retry_after(Some("Sun, 06 Nov 1994 08:49:37 GMT"), Some("1750"), now),
        Some(Duration::from_secs(2)),
    );
    assert_eq!(
        retry_after(Some("1"), Some("1750"), now),
        Some(Duration::from_millis(1750))
    );
    assert_eq!(retry_after(Some("86401"), Some("invalid"), now), None);
}

#[tokio::test]
async fn known_permanent_provider_errors_end_after_one_request() {
    let policy_frame = sse(&[json!({
        "type":"error", "error":{"code":"invalid_access_program","message":"private sample"}
    })]);
    let quota_frame = sse(&[json!({
        "type":"error", "error":{"type":"usage_limit_reached","resets_at":1796418000}
    })]);
    for (status, headers, body, code) in [
        (
            403,
            "X-Request-Id: synthetic-403\r\n",
            r#"{"detail":{"code":"invalid_workspace_selected","message":"private sample"}}"#.into(),
            "provider_blocked",
        ),
        (
            429,
            "",
            r#"{"error":{"code":"project_spend_limit_exceeded","message":"private sample"}}"#
                .into(),
            "provider_quota",
        ),
        (
            429,
            "X-RateLimit-Limit-Requests: 0\r\n",
            String::new(),
            "provider_quota",
        ),
        (
            503,
            "X-Should-Retry: false\r\n",
            String::new(),
            "provider_unavailable",
        ),
        (200, "", policy_frame, "provider_blocked"),
        (200, "", quota_frame, "provider_quota"),
    ] {
        let (url, server) = server_with_headers(vec![(status, headers, body)], &[]);
        let auth = credential(url, Protocol::OpenaiResponses);
        let options = options();
        let (_stop, signal) = watch::channel(false);
        let mut inference = request(&auth, &options);
        inference.secondary_available = true;
        let error = inference
            .run(signal, |_| Ok(()), Duration::ZERO)
            .await
            .unwrap_err();
        assert_eq!(error.code, code);
        assert!(!retryable(&error));
        assert!(!error.message.contains("private sample"));
        assert_eq!(server.join().unwrap().len(), 1);
    }
}

#[tokio::test]
async fn configured_secondary_shortens_only_consecutive_stalls_or_long_server_waits() {
    let failure = json!({"type":"error","error":{"type":"api_error","message":"synthetic"}});
    let empty = sse(std::slice::from_ref(&failure));
    let partial = sse(&[
        json!({"type":"response.output_text.delta","delta":"Partial"}),
        failure,
    ]);
    let waiting = sse(&[json!({
        "type":"error",
        "error":{"code":"server_is_overloaded","headers":{"Retry-After-Ms":"45000"}}
    })]);
    for (bodies, expected, delay) in [
        (vec![empty.clone(); 3], "provider_retry_exhausted", None),
        (
            vec![waiting],
            "provider_retry_exhausted",
            Some(Duration::from_secs(45)),
        ),
        (
            vec![
                empty.clone(),
                empty.clone(),
                partial,
                empty.clone(),
                empty,
                complete(Protocol::OpenaiResponses),
            ],
            "ok",
            None,
        ),
    ] {
        let expected_requests = bodies.len();
        let (url, server) = server(bodies.into_iter().map(|body| (200, body)).collect());
        let auth = credential(url, Protocol::OpenaiResponses);
        let options = options();
        let (_stop, signal) = watch::channel(false);
        let mut inference = request(&auth, &options);
        inference.secondary_available = true;
        let result = tokio::time::timeout(
            Duration::from_secs(5),
            inference.run(signal, |_| Ok(()), Duration::ZERO),
        )
        .await
        .unwrap();
        if expected == "ok" {
            assert_eq!(result.unwrap().text, "Concluído");
        } else {
            let error = result.unwrap_err();
            assert_eq!(error.code, expected);
            assert_eq!(error.retry_after, delay);
        }
        assert_eq!(server.join().unwrap().len(), expected_requests);
    }
}

#[tokio::test]
async fn explicit_output_limits_keep_partial_text_and_do_not_repeat_inference() {
    for (protocol, events) in [
        (
            Protocol::OpenaiResponses,
            vec![
                json!({"type":"response.output_text.delta","delta":"Partial"}),
                json!({"type":"response.incomplete","response":{"incomplete_details":{"reason":"max_output_tokens"}}}),
            ],
        ),
        (
            Protocol::OpenaiCompletions,
            vec![
                json!({"choices":[{"index":0,"delta":{"content":"Partial"},"finish_reason":"length"}]}),
            ],
        ),
        (
            Protocol::AnthropicMessages,
            vec![
                json!({"type":"message_start","message":{"usage":{"input_tokens":1}}}),
                json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
                json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Partial"}}),
                json!({"type":"content_block_stop","index":0}),
                json!({"type":"message_delta","delta":{"stop_reason":"max_tokens"},"usage":{"output_tokens":1}}),
            ],
        ),
    ] {
        let (url, server) = server(vec![(200, sse(&events))]);
        let auth = credential(url, protocol);
        let options = options();
        let (_stop, signal) = watch::channel(false);
        let mut text = String::new();
        let error = request(&auth, &options)
            .run(
                signal,
                |delta| {
                    if let Delta::Text(value) = delta {
                        text.push_str(&value);
                    }
                    Ok(())
                },
                Duration::ZERO,
            )
            .await
            .unwrap_err();
        assert_eq!(error.code, "provider_output_limit");
        assert_eq!(text, "Partial");
        assert_eq!(server.join().unwrap().len(), 1);
    }
}

fn request<'a>(credential: &'a CodexCredential, options: &'a TurnOptions) -> Request<'a> {
    Request {
        authentication: None,
        client: super::super::http_client().unwrap(),
        credential,
        options,
        capabilities: ModelCapabilities::resolve_for_options(credential, options),
        session_id: "session",
        instructions: "Synthetic test",
        input: vec![json!({"role":"user","content":"Continue"})],
        tools: vec![],
        telemetry: super::super::super::telemetry::trace("session", "retry-test"),
        secondary_available: false,
        initial_failure: None,
    }
}

#[tokio::test]
async fn generation_deltas_reconcile_usage_across_wire_protocols() {
    for protocol in [
        Protocol::OpenaiCompletions,
        Protocol::OpenaiResponses,
        Protocol::AnthropicMessages,
    ] {
        let (url, server) = server(vec![(200, complete(protocol))]);
        let auth = credential(url, protocol);
        let options = options();
        let (_stop, signal) = watch::channel(false);
        let mut metrics = vec![];
        request(&auth, &options)
            .run(
                signal,
                |delta| {
                    if let Delta::Generation(sample) = delta {
                        metrics.push(sample);
                    }
                    Ok(())
                },
                Duration::ZERO,
            )
            .await
            .unwrap();
        assert!(metrics.iter().any(|sample| sample.estimated));
        let final_sample = metrics.last().unwrap();
        assert_eq!(final_sample.output_tokens, 4);
        assert!(!final_sample.estimated);
        assert_eq!(server.join().unwrap().len(), 1);
    }
}

#[tokio::test]
async fn auth_recovery_replays_only_inference_once_and_never_retries_forbidden() {
    for statuses in [vec![401, 200], vec![401, 401], vec![403]] {
        let protocol = Protocol::OpenaiResponses;
        let (url, server) = server_with_headers(
            statuses
                .iter()
                .map(|status| {
                    (
                        *status,
                        "",
                        if *status == 200 {
                            complete(protocol)
                        } else {
                            "{}".into()
                        },
                    )
                })
                .collect(),
            &[
                "authorization: bearer previous-access",
                "authorization: bearer updated-access",
            ],
        );
        let mut credential = CodexCredential::new(
            "previous-access",
            "synthetic-refresh",
            i64::MAX,
            "original",
            None,
            None,
        );
        credential.test_responses_endpoint = Some(format!("{url}/responses"));
        let options = options();
        let home = tempfile::tempdir().unwrap();
        let state = crate::persistence::AppState::default();
        let alias = "openai-codex-test";
        state
            .with_connection(home.path(), |db| {
                crate::persistence::insert_provider_account(db, alias, "original", None)
            })
            .unwrap();
        let (token_url, token_server) = if statuses[0] == 401 {
            let (url, server) = crate::openai_codex::oauth_tests::fake_token_server(
                r#"{"access_token":"updated-access","refresh_token":"updated-refresh","expires_in":3600}"#.into(),
                "200 OK",
            );
            (url, Some(server))
        } else {
            (format!("{url}/no-refresh-expected"), None)
        };
        let auth = auth::Authentication::new(
            state.clone(),
            crate::openai_codex::OpenAiCodexState::with_test_refresh_endpoint(
                alias,
                &credential,
                token_url,
            ),
            home.path().to_path_buf(),
            alias.into(),
            credential.clone(),
        );
        let mut inference = request(&credential, &options);
        inference.authentication = Some(&auth);
        let (_send, signal) = watch::channel(false);
        let result = inference.run(signal, |_| Ok(()), Duration::ZERO).await;
        if statuses.last() == Some(&200) {
            assert_eq!(result.unwrap().text, "Concluído");
        } else {
            assert_eq!(result.unwrap_err().code, "provider_auth");
        }
        if let Some(token_server) = token_server {
            assert!(token_server
                .join()
                .unwrap()
                .contains("grant_type=refresh_token"));
        }
        let requests = server.join().unwrap();
        assert_eq!(requests.len(), statuses.len());
        if requests.len() == 2 {
            assert_eq!(requests[0], requests[1]);
        }
        state.close();
    }
}

#[tokio::test]
async fn harness_evaluation_provider_recovers_transient_failures_across_custom_protocols() {
    let mut provider_requests = 0;
    let mut input_tokens = 0;
    let mut output_tokens = 0;
    for protocol in [
        Protocol::OpenaiCompletions,
        Protocol::OpenaiResponses,
        Protocol::AnthropicMessages,
    ] {
        let (url, server) = server(vec![
            (502, "private upstream body".into()),
            (0, String::new()),
            (200, complete(protocol)),
        ]);
        let auth = credential(url, protocol);
        let options = options();
        let (_stop, signal) = watch::channel(false);
        let mut attempts = vec![];
        let result = request(&auth, &options)
            .run(
                signal,
                |delta| {
                    if let Delta::Retry(status) = delta {
                        if let Some(status) = &status {
                            assert!(!status.message.contains("private"));
                        }
                        attempts.push(status.map(|s| s.attempt));
                    }
                    Ok(())
                },
                Duration::ZERO,
            )
            .await
            .unwrap();
        assert_eq!(result.text, "Concluído");
        let usage = result.usage.unwrap();
        input_tokens += usage.input_tokens;
        output_tokens += usage.output_tokens;
        assert_eq!(attempts, vec![Some(1), Some(2), None]);
        let requests = server.join().unwrap();
        provider_requests += requests.len() as u64;
        assert_eq!(requests.len(), 3);
        assert!(requests.windows(2).all(|pair| pair[0] == pair[1]));
    }
    assert_runtime_report(
        "provider-transient-recovery",
        RuntimeReport::new(
            "completed",
            [
                ("errors", 6),
                ("inputTokens", input_tokens),
                ("outputTokens", output_tokens),
                ("providerRequests", provider_requests),
                ("recoveries", 3),
                ("retries", 6),
                ("steps", provider_requests),
            ],
        ),
    );
}

#[tokio::test]
async fn partial_output_does_not_reset_the_consecutive_failure_budget() {
    let partial = sse(&[
        json!({"choices":[{"index":0,"delta":{"content":"Texto parcial"},"finish_reason":null}]}),
    ]);
    let (url, server) = server(vec![(200, partial); 6]);
    let auth = credential(url, Protocol::OpenaiCompletions);
    let options = options();
    let (_stop, signal) = watch::channel(false);
    let mut attempts = vec![];
    let error = request(&auth, &options)
        .run(
            signal,
            |delta| {
                if let Delta::Retry(Some(status)) = delta {
                    attempts.push(status.attempt);
                }
                Ok(())
            },
            Duration::ZERO,
        )
        .await
        .err()
        .unwrap();
    assert_eq!(error.code, "provider_retry_exhausted");
    assert_eq!(attempts, vec![1, 2, 3, 4, 5]);
    assert_eq!(server.join().unwrap().len(), 6);
}

#[tokio::test]
async fn streamed_overload_retries_but_streamed_authentication_failure_does_not() {
    for (kind, expected) in [
        ("overloaded_error", None),
        ("authentication_error", Some("provider_auth")),
    ] {
        let protocol = Protocol::AnthropicMessages;
        let mut replies = vec![(
            200,
            sse(&[json!({"type":"error","error":{"type":kind,"message":"private details"}})]),
        )];
        if expected.is_none() {
            replies.push((200, complete(protocol)));
        }
        let (url, server) = server(replies);
        let auth = credential(url, protocol);
        let options = options();
        let (_stop, signal) = watch::channel(false);
        let result = request(&auth, &options)
            .run(signal, |_| Ok(()), Duration::ZERO)
            .await;
        if let Some(code) = expected {
            let error = result.err().unwrap();
            assert_eq!(error.code, code);
            assert!(!error.message.contains("private"));
            assert_eq!(server.join().unwrap().len(), 1);
        } else {
            assert_eq!(result.unwrap().text, "Concluído");
            assert_eq!(server.join().unwrap().len(), 2);
        }
    }
}

#[tokio::test]
async fn stops_after_five_reconnections_and_preserves_a_safe_terminal_error() {
    let (url, server) = server(vec![(503, "private body".into()); 6]);
    let auth = credential(url, Protocol::OpenaiCompletions);
    let options = options();
    let (_stop, signal) = watch::channel(false);
    let mut attempts = vec![];
    let error = request(&auth, &options)
        .run(
            signal,
            |delta| {
                if let Delta::Retry(Some(status)) = delta {
                    attempts.push(status.attempt);
                }
                Ok(())
            },
            Duration::ZERO,
        )
        .await
        .err()
        .unwrap();
    assert_eq!(error.code, "provider_retry_exhausted");
    assert!(error.message.contains("5 tentativas consecutivas"));
    assert!(!error.message.contains("private"));
    assert_eq!(
        error.provider_metadata.as_deref().unwrap().http_status,
        Some(503)
    );
    assert_eq!(attempts, vec![1, 2, 3, 4, 5]);
    assert_eq!(server.join().unwrap().len(), 6);
}

#[tokio::test]
async fn cancellation_interrupts_backoff_without_another_request() {
    let (url, server) = server(vec![(502, String::new())]);
    let auth = credential(url, Protocol::OpenaiCompletions);
    let options = options();
    let (stop, signal) = watch::channel(false);
    let result = tokio::time::timeout(
        Duration::from_secs(2),
        request(&auth, &options).run(
            signal,
            |delta| {
                if let Delta::Retry(Some(_)) = delta {
                    stop.send(true).unwrap();
                }
                Ok(())
            },
            Duration::from_secs(30),
        ),
    )
    .await
    .unwrap();
    assert_eq!(result.err().unwrap().code, "cancelled");
    assert_eq!(server.join().unwrap().len(), 1);
}

#[tokio::test]
async fn authentication_bad_requests_and_context_overflow_do_not_retry() {
    for (status, body, expected) in [
        (401, "private".into(), "provider_auth"),
        (400, "private".into(), "provider_request"),
        (
            400,
            json!({"error":{"code":"context_length_exceeded"}}).to_string(),
            "context_overflow",
        ),
    ] {
        let (url, server) = server(vec![(status, body)]);
        let auth = credential(url, Protocol::OpenaiCompletions);
        let options = options();
        let (_stop, signal) = watch::channel(false);
        let error = request(&auth, &options)
            .run(
                signal,
                |delta| {
                    assert!(!matches!(delta, Delta::Retry(_)));
                    Ok(())
                },
                Duration::ZERO,
            )
            .await
            .err()
            .unwrap();
        assert_eq!(error.code, expected);
        assert_eq!(server.join().unwrap().len(), 1);
    }
}

#[tokio::test]
async fn partial_stream_is_replaced_without_replaying_completed_tool_results() {
    let partial = sse(&[
        json!({"choices":[{"index":0,"delta":{"content":"Texto parcial"},"finish_reason":null}]}),
    ]);
    let protocol = Protocol::OpenaiCompletions;
    let (url, server) = server(vec![(200, partial), (200, complete(protocol))]);
    let auth = credential(url, protocol);
    let options = options();
    let (_stop, signal) = watch::channel(false);
    let mut request = request(&auth, &options);
    request.tools = vec![
        json!({"type":"function","name":"write","description":"Write","parameters":{"type":"object","properties":{}}}),
    ];
    request.input.extend([
        json!({"type":"function_call","call_id":"already-done","name":"write","arguments":"{}"}),
        json!({"type":"function_call_output","call_id":"already-done","output":"Arquivo salvo"}),
    ]);
    let mut visible = String::new();
    let mut resets = 0;
    let result = request
        .run(
            signal,
            |delta| {
                match delta {
                    Delta::Text(text) => visible.push_str(&text),
                    Delta::Reset => {
                        assert_eq!(visible, "Texto parcial");
                        visible.clear();
                        resets += 1;
                    }
                    _ => {}
                }
                Ok(())
            },
            Duration::ZERO,
        )
        .await
        .unwrap();
    assert_eq!(resets, 1);
    assert_eq!(visible, "Concluído");
    assert!(tool_calls(&result.output).unwrap().is_empty());
    let requests = server.join().unwrap();
    assert_eq!(requests[0], requests[1]);
    let tools: Vec<_> = requests[1]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["role"] == "tool")
        .collect();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0]["content"], "Arquivo salvo");
}

#[tokio::test]
async fn harness_evaluation_late_provider_request_preserves_completed_tool_results() {
    let (url, server) = server(vec![(400, "invalid request".into())]);
    let auth = credential(url, Protocol::OpenaiCompletions);
    let options = options();
    let (_stop, signal) = watch::channel(false);
    let mut scripted = request(&auth, &options);
    scripted.tools = vec![
        json!({"type":"function","name":"read","description":"Read","parameters":{"type":"object","properties":{}}}),
    ];
    scripted.input.extend([
        json!({"type":"function_call","call_id":"durable-read","name":"read","arguments":"{}"}),
        json!({"type":"function_call_output","call_id":"durable-read","output":"Conteúdo preservado"}),
    ]);
    let mut retries = 0;
    let error = scripted
        .run(
            signal,
            |delta| {
                if matches!(delta, Delta::Retry(Some(_))) {
                    retries += 1;
                }
                Ok(())
            },
            Duration::ZERO,
        )
        .await
        .err()
        .unwrap();
    assert_eq!(error.code, "provider_request");
    assert_eq!(retries, 0);

    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 1);
    let durable: Vec<_> = requests[0]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|message| message["role"] == "tool")
        .collect();
    assert_eq!(durable.len(), 1);
    assert_eq!(durable[0]["content"], "Conteúdo preservado");
    assert_runtime_report(
        "provider-late-request-error",
        RuntimeReport::new(
            "error",
            [
                ("errors", 1),
                ("persistedToolResults", durable.len() as u64),
                ("providerRequests", requests.len() as u64),
                ("retries", retries),
                ("steps", 1),
                ("toolCalls", 1),
            ],
        ),
    );
}

#[tokio::test]
async fn storage_failure_in_stream_callback_is_not_retried() {
    let protocol = Protocol::OpenaiCompletions;
    let (url, server) = server(vec![(200, complete(protocol))]);
    let auth = credential(url, protocol);
    let options = options();
    let (_stop, signal) = watch::channel(false);
    let result = request(&auth, &options)
        .run(signal, |_| Err(AgentError::storage()), Duration::ZERO)
        .await;
    assert_eq!(result.err().unwrap().code, "session_storage");
    assert_eq!(server.join().unwrap().len(), 1);
}

#[tokio::test]
async fn a_successful_inference_resets_the_consecutive_failure_budget() {
    let protocol = Protocol::OpenaiCompletions;
    let mut replies = vec![(502, String::new()); 5];
    replies.push((200, complete(protocol)));
    replies.extend(replies.clone());
    let (url, server) = server(replies);
    let auth = credential(url, protocol);
    let options = options();
    let (_stop, signal) = watch::channel(false);
    for _ in 0..2 {
        let mut attempts = vec![];
        request(&auth, &options)
            .run(
                signal.clone(),
                |delta| {
                    if let Delta::Retry(Some(status)) = delta {
                        attempts.push(status.attempt);
                    }
                    Ok(())
                },
                Duration::ZERO,
            )
            .await
            .unwrap();
        assert_eq!(attempts, vec![1, 2, 3, 4, 5]);
    }
    assert_eq!(server.join().unwrap().len(), 12);
}

#[test]
fn backoff_is_exponential_and_respects_provider_retry_after() {
    let delays: Vec<_> = (1..=5)
        .map(|attempt| backoff(attempt, Duration::from_secs(2), None).as_secs())
        .collect();
    assert_eq!(delays, vec![2, 4, 8, 16, 30]);
    assert_eq!(
        backoff(2, Duration::from_secs(2), Some(Duration::from_secs(60))).as_secs(),
        60
    );
    for code in [
        "cancelled",
        "session_storage",
        "history_limit",
        "context_overflow",
        "provider_auth",
        "provider_request",
        "provider_model_unsupported",
    ] {
        assert!(!retryable(&AgentError::new(code, "test")));
    }
}
