use super::*;

#[test]
fn tools_publish_find_open_and_read_the_same_project_artifact() {
    let home = tempfile::tempdir().unwrap();
    let repo = tempfile::tempdir().unwrap();
    let state = AppState::default();
    let conversation = state
        .with_connection(home.path(), |db| {
            let project = crate::artifacts::tests::create_project(db, repo.path())?;
            library::create_bot_conversation(db, home.path(), &project).map(|(id, _)| id)
        })
        .unwrap();
    let invoke = |tool, input| {
        dispatch(
            None,
            &state,
            home.path(),
            &conversation,
            format!("{tool}-{input}"),
            tool,
            input,
        )
    };
    let receipt = invoke(
        PUBLISH,
        json!({"title":"Projeção","filename":"map.htm","content":"<h1>Mapa</h1>"}),
    )
    .unwrap();
    let id = &receipt["artifact"]["id"];
    assert_eq!(
        invoke(OPEN, json!({"artifactId":id})).unwrap()["artifact"]["mime"],
        "text/html"
    );
    assert_eq!(
        invoke(LIST, json!({"query":"map.htm"})).unwrap()["items"][0]["id"],
        *id
    );
    assert_eq!(
        invoke(READ, json!({"artifactId":id})).unwrap()["content"],
        "<h1>Mapa</h1>"
    );
    assert_eq!(
        invoke(
            PUBLISH,
            json!({"title":"Both","filename":"test.md","path":"map.md","content":"test"})
        )
        .unwrap_err()
        .code,
        "artifact_arguments"
    );
    assert_eq!(
        invoke(
            PUBLISH,
            json!({"title":"Parent","filename":"test.md","path":"../test.md"})
        )
        .unwrap_err()
        .code,
        "artifact_source"
    );
    std::fs::write(repo.path().join("table.csv"), b"item,total\nA,4\n").unwrap();
    assert_eq!(
        invoke(
            PUBLISH,
            json!({"title":"Tabela","filename":"table.csv","path":"table.csv"})
        )
        .unwrap()["artifact"]["mime"],
        "text/csv"
    );
}

#[test]
fn direct_chat_artifacts_embed_the_selected_original_and_reuse_it_in_revisions() {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let home = tempfile::tempdir().unwrap();
    let state = AppState::default();
    let (conversation, other) = state
        .with_connection(home.path(), |db| {
            library::companion::ensure_global(db, home.path())?;
            let global = library::companion::GLOBAL_PROJECT_ID;
            Ok::<_, library::LibraryError>((
                library::create_bot_conversation(db, home.path(), global)?.0,
                library::create_bot_conversation(db, home.path(), global)?.0,
            ))
        })
        .unwrap();
    // A full-size original exercises the HTML preview path above the ordinary text cap.
    let mut sequence = 1_u32;
    let pixels = (0..800 * 800 * 3)
        .map(|_| {
            sequence ^= sequence << 13;
            sequence ^= sequence >> 17;
            sequence ^= sequence << 5;
            sequence as u8
        })
        .collect();
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_raw(800, 800, pixels)
        .unwrap()
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let original = png.into_inner();
    let attachment =
        attachments::store(home.path(), &conversation, "primeira-praia.png", &original).unwrap();
    let mut other_png = std::io::Cursor::new(Vec::new());
    image::RgbImage::new(8, 8)
        .write_to(&mut other_png, image::ImageFormat::Png)
        .unwrap();
    let other_image =
        attachments::store(home.path(), &other, "outra.png", other_png.get_ref()).unwrap();
    let invoke = |chat: &str, key: &str, tool, input| {
        dispatch(None, &state, home.path(), chat, key.into(), tool, input)
    };
    let images = invoke(&conversation, "images", LIST_IMAGES, json!({})).unwrap();
    assert_eq!(images["images"].as_array().unwrap().len(), 1);
    assert_eq!(images["images"][0]["id"], attachment.id);
    assert_eq!(images["images"][0]["position"], 1);
    let template = format!("<img alt=\"Praia\" src=\"jarvis-image:{}\">", attachment.id);
    let foreign = format!("<img src=\"jarvis-image:{}\">", other_image.id);
    assert_eq!(
        invoke(
            &conversation,
            "foreign",
            PUBLISH,
            json!({"title":"Cartão", "filename":"postal.html", "content":foreign})
        )
        .unwrap_err()
        .code,
        "artifact_image"
    );

    let input = json!({"title":"Cartão", "filename":"postal.html", "content":template});
    let receipt = invoke(&conversation, "publish", PUBLISH, input.clone()).unwrap();
    assert_eq!(
        invoke(&conversation, "publish", PUBLISH, input).unwrap(),
        receipt
    );
    let id = receipt["artifact"]["id"].as_str().unwrap();
    let read = |revision| {
        state
            .with_connection(home.path(), |db| {
                store::read(db, &store::scope(db, &conversation)?, id, Some(revision))
            })
            .unwrap()
    };
    let (entry, bytes) = read(1);
    assert!(bytes.len() > super::super::PREVIEW_BYTES);
    let assert_original = |html: &str| {
        let encoded = html
            .split_once(";base64,")
            .unwrap()
            .1
            .split_once('"')
            .unwrap()
            .0;
        assert_eq!(STANDARD.decode(encoded).unwrap(), original);
    };
    match super::super::preview(&entry, bytes) {
        super::super::Preview::Html { rendered, source } => {
            assert_eq!(source, template);
            assert_original(&rendered);
        }
        _ => panic!("the image-backed HTML should have a preview"),
    }
    let draft = invoke(&conversation, "read", READ, json!({"artifactId":id})).unwrap();
    assert_eq!(draft["content"], template);
    assert!(draft["nextOffset"].is_null());

    std::fs::remove_dir_all(attachments::directory(home.path(), &conversation).unwrap()).unwrap();
    let updated = format!("<main>{template}</main>");
    let next = invoke(&conversation, "revision", PUBLISH, json!({"title":"Cartão", "filename":"postal.html", "content":updated, "artifactId":id, "expectedRevision":1})).unwrap();
    assert_eq!(next["artifact"]["revision"], 2);
    assert_original(text(&read(2).1).unwrap());
}
