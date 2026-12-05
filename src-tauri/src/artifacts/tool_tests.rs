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
