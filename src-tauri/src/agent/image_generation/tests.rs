use super::*;

fn png() -> Vec<u8> {
    let mut bytes = std::io::Cursor::new(vec![]);
    image::DynamicImage::new_rgb8(8, 6)
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    bytes.into_inner()
}

#[test]
fn image_settings_use_an_active_chatgpt_account_without_checking_chat_models() {
    let home = tempfile::tempdir().unwrap();
    let state = AppState::default();
    assert!(!enabled(&state, home.path()));
    state.with_connection(home.path(), |db| {
        db.execute_batch("INSERT INTO provider_accounts(alias,provider_kind,account_id) VALUES ('codex','openai-codex','id'), ('other','custom','some-id');")
            .map_err(|_| AgentError::storage())
    }).unwrap();
    assert!(save(&state, home.path(), Some("other".into())).is_err());
    assert_eq!(
        save(&state, home.path(), Some("codex".into()))
            .unwrap()
            .model
            .as_deref(),
        Some(MODEL)
    );
    assert!(enabled(&state, home.path()));
    assert!(save(&state, home.path(), None)
        .unwrap()
        .account_alias
        .is_none());
    assert!(!enabled(&state, home.path()));
}

#[tokio::test]
async fn disabled_generation_fails_without_credentials_or_network() {
    let home = tempfile::tempdir().unwrap();
    let (_send, signal) = watch::channel(false);
    let result = execute(
        &AppState::default(),
        &OpenAiCodexState::default(),
        home.path(),
        &"a".repeat(32),
        &json!({"prompt":"Uma árvore"}),
        signal,
    )
    .await;
    assert_eq!(result.unwrap_err().code, "image_generation");
}

#[tokio::test]
async fn codex_images_routes_generation_and_edits_with_owned_references_and_stores_results() {
    use axum::{extract::Request, routing::post, Json, Router};
    let home = tempfile::tempdir().unwrap();
    let conversation = "a".repeat(32);
    let item = attachments::store(home.path(), &conversation, "reference.png", &png()).unwrap();
    let edit =
        arguments(&json!({"prompt":"Recolorir","aspect_ratio":"16:9","image_ids":[item.id]}))
            .unwrap();
    assert!(request_body(home.path(), &"b".repeat(32), &edit).is_err());
    let generate = arguments(&json!({"prompt":"Uma árvore","aspect_ratio":"2:3"})).unwrap();
    let render = |request: Request| async move {
        let (parts, body) = request.into_parts();
        assert_eq!(parts.headers["authorization"], "Bearer test-token");
        assert_eq!(parts.headers["chatgpt-account-id"], "test-account");
        assert_eq!(parts.headers["originator"], "jarvis");
        assert!(parts.headers.contains_key("x-codex-image-turn-id"));
        let body = axum::body::to_bytes(body, 2 * 1024 * 1024).await.unwrap();
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["model"], "gpt-image-2");
        if parts.uri.path().ends_with("/edits") {
            assert!(body["images"][0]["image_url"]
                .as_str()
                .unwrap()
                .starts_with("data:image/png;base64,"));
            assert!(body["prompt"].as_str().unwrap().contains("16:9"));
        } else {
            assert!(body.get("images").is_none());
            assert_eq!(body["size"], "1024x1536");
        }
        Json(
            json!({"data":[{"b64_json":STANDARD.encode(png()),"image_metadata":{"private":"omitted"}}]}),
        )
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/backend-api", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            Router::new()
                .route("/backend-api/codex/images/generations", post(render))
                .route("/backend-api/codex/images/edits", post(render)),
        )
        .await
        .unwrap()
    });
    let credential: CodexCredential = serde_json::from_value(json!({"version":1,"access":"test-token","refresh":"test","expires":9999999999999u64,"accountId":"test-account"})).unwrap();
    let (_send, signal) = watch::channel(false);
    for args in [generate, edit] {
        let (operation, body) = request_body(home.path(), &conversation, &args).unwrap();
        let output = send_images(
            &reqwest::Client::new(),
            &url,
            operation,
            &body,
            &credential,
            signal.clone(),
        )
        .await
        .unwrap();
        assert_eq!(output, vec![png()]);
        let raw = persist(home.path(), &conversation, "codex", output).unwrap();
        assert!(!raw.contains("base64") && !raw.contains("private") && !raw.contains("test-token"));
        let result: Value = serde_json::from_str(&raw).unwrap();
        let id = result["images"][0]["id"].as_str().unwrap();
        assert_eq!(
            attachments::metadata(home.path(), &conversation, id)
                .unwrap()
                .kind,
            "image"
        );
    }
    server.abort();
}

#[test]
fn invalid_provider_output_and_partial_storage_do_not_expose_raw_data() {
    for body in [
        json!({"error":{"message":"sensitive"}}),
        json!({"data":[]}),
        json!({"data":[{"b64_json":"invalid"}]}),
    ] {
        let error = decode_response(&serde_json::to_vec(&body).unwrap()).unwrap_err();
        assert!(!error.message.contains("sensitive"));
    }
    let home = tempfile::tempdir().unwrap();
    let owner = "a".repeat(32);
    let error = persist(
        home.path(),
        &owner,
        "codex",
        vec![png(), b"not an image".to_vec()],
    )
    .unwrap_err();
    let receipt: Value = serde_json::from_str(error.tool_result.as_deref().unwrap()).unwrap();
    assert!(attachments::metadata(
        home.path(),
        &owner,
        receipt["sourceImageIds"][0].as_str().unwrap()
    )
    .is_ok());
}
