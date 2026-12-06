use super::*;

const PROJECT: &str = "a123456789abcdef0123456789abcdef";

fn legacy_export() -> Export {
    parse_export(br#"{"_schema":1}
{"id":"legacy-1","title":"Epic","issue_type":"epic","status":"closed"}
{"id":"legacy-2","title":"Task","status":"blocked","parent":"legacy-1","comments":[{"id":"1","issue_id":"legacy-2","author":"User","text":"Keep this"}],"metadata":{"jarvis_conversation":"unknown","extra":true}}
{"_type":"memory","id":"private","content":"Excluded"}
{"id":"gone","status":"tombstone"}"#, true).unwrap()
}

#[test]
fn merges_only_regular_tasks_and_remaps_their_relationships() {
    let input = legacy_export();
    let prefix = format!("j{PROJECT}");
    let tasks = remap(&input, &Export::new(), &prefix).unwrap();
    assert_eq!(tasks.len(), 2);
    let epic = task_id(&prefix, "legacy-1");
    let child = task_id(&prefix, "legacy-2");
    tools::issue_id(&child, &prefix).unwrap();
    assert_eq!(tasks[&epic]["status"], "closed");
    assert_eq!(tasks[&child]["status"], "blocked");
    assert_eq!(tasks[&child]["dependencies"][0]["depends_on_id"], epic);
    assert_eq!(tasks[&child]["comments"][0]["issue_id"], child);
    assert_eq!(tasks[&child]["metadata"]["extra"], true);
    assert!(tasks[&child]["metadata"]
        .get("jarvis_conversation")
        .is_none());
    assert!(tasks[&child]["comments"][0].get("id").is_none());
    assert!(remap(&input, &tasks, &prefix).is_ok());
    let mut incomplete = tasks.clone();
    incomplete.get_mut(&child).unwrap()["dependencies"] = json!([]);
    incomplete.get_mut(&child).unwrap()["title"] = json!("Edited locally");
    assert!(verify_tasks(&incomplete, &tasks).is_err());
    let (repairs, imported) = import_rows(&tasks, &incomplete);
    assert_eq!(imported, 0);
    assert_eq!(repairs[&child]["title"], "Edited locally");
    assert_eq!(repairs[&child]["dependencies"][0]["depends_on_id"], epic);
    assert_eq!(repairs[&child]["comments"], json!([]));
    incomplete.get_mut(&child).unwrap()["metadata"][PROVENANCE] = Value::Null;
    assert!(remap(&input, &incomplete, &prefix).is_err());
    let mut orphaned = input;
    orphaned.get_mut("legacy-2").unwrap()["parent"] = json!("absent");
    assert!(remap(&orphaned, &Export::new(), &prefix).is_err());
}

#[test]
fn archive_preserves_the_original_instructions_and_rejects_an_existing_archive() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let tracker = root.join(source::TRACKER);
    let archive = root.join(source::ARCHIVE);
    fs::create_dir(&tracker).unwrap();
    fs::create_dir(&archive).unwrap();
    let bytes = b"original\r\n";
    fs::write(root.join("AGENTS.md"), bytes).unwrap();
    let original = source::instructions(root, &tracker).unwrap().unwrap();
    fs::write(tracker.join("AGENTS.md"), b"previous").unwrap();
    assert!(source::instructions(root, &tracker).is_err());
    fs::remove_file(tracker.join("AGENTS.md")).unwrap();
    source::back_up_instructions(&tracker, &original).unwrap();
    source::back_up_instructions(&tracker, &original).unwrap();
    source::mark_verified(&tracker, PROJECT).unwrap();
    assert!(source::archive(root, None).is_err());
    assert!(tracker.is_dir());
    fs::remove_dir(&archive).unwrap();
    source::archive(root, None).unwrap();
    assert!(!tracker.exists());
    assert_eq!(fs::read(root.join("AGENTS.md")).unwrap(), bytes);
    assert_eq!(fs::read(archive.join("AGENTS.md")).unwrap(), bytes);
    assert!(source::matches_receipt(&archive, PROJECT).unwrap());
    assert!(!source::matches_receipt(&archive, "unrelated").unwrap());
}

#[tokio::test]
#[ignore = "requires the pinned bd executable set in MUTIRA_TEST_BD_DIR"]
async fn imports_embedded_beads_and_archives_only_after_verification() {
    let package = PathBuf::from(std::env::var_os("MUTIRA_TEST_BD_DIR").unwrap());
    let home = tempfile::tempdir().unwrap();
    let checkout = tempfile::tempdir().unwrap();
    let root = checkout.path();
    let beads = Beads {
        package: package.clone(),
        home: home.path().to_owned(),
        project: PROJECT.into(),
        session: PROJECT.into(),
        plan: false,
    };
    let (_sender, signal) = watch::channel(false);
    fs::create_dir(root.join("host")).unwrap();
    fs::write(root.join("AGENTS.md"), b"local project notes\r\n").unwrap();
    let cli = |args: &[&str]| {
        let mut command = process::command(&package, root, "fixture");
        command.args(args);
        process::run(command, signal.clone())
    };
    cli(&[
        "init",
        "--server=false",
        "--skip-hooks",
        "--skip-agents",
        "--non-interactive",
        "--prefix",
        "external",
    ])
    .await
    .unwrap();
    let epic = cli(&[
        "create",
        "Existing epic",
        "--id",
        "external-one",
        "--type",
        "epic",
        "--json",
    ])
    .await
    .unwrap();
    assert!(epic.contains("external-one"));
    let created = cli(&[
        "create",
        "Task needing review",
        "--parent",
        "external-one",
        "--json",
    ])
    .await
    .unwrap();
    let created: Value = serde_json::from_str(&created).unwrap();
    let child_id = created["id"].as_str().unwrap();
    cli(&["create", "Dependency", "--id", "external-three", "--json"])
        .await
        .unwrap();
    cli(&["dep", "add", child_id, "external-three"])
        .await
        .unwrap();
    cli(&["comments", "add", child_id, "Preserve the comment"])
        .await
        .unwrap();
    cli(&["close", "external-three", "--reason=Done"])
        .await
        .unwrap();
    cli(&["update", child_id, "--status=blocked"])
        .await
        .unwrap();
    fs::write(
        root.join(source::TRACKER).join("issues.jsonl"),
        b"{\"id\":\"stale\",\"title\":\"Not authoritative\"}\n",
    )
    .unwrap();
    fs::write(
        root.join(source::TRACKER).join("config.yaml"),
        b"export:\n  exclude_owners: jarvis-fixture\n",
    )
    .unwrap();

    let _lock = beads.lock(signal.clone()).await.unwrap();
    beads.initialize(signal.clone()).await.unwrap();
    let native = format!("{}-native", beads.prefix());
    beads
        .run(
            &[
                "create".into(),
                "Task needing review".into(),
                "--id".into(),
                native.clone(),
            ],
            true,
            signal.clone(),
        )
        .await
        .unwrap();
    let receipt = import_checkout(&beads, root, signal.clone(), || Ok(()), || {})
        .await
        .unwrap();
    assert_eq!(receipt.imported, 3);
    assert_eq!(receipt.already_imported, 0);
    assert_eq!(
        read_receipt(&storage(&beads.home, PROJECT), root)
            .unwrap()
            .unwrap()
            .message_id,
        receipt.message_id
    );
    assert!(!root.join(source::TRACKER).exists());
    assert_eq!(
        fs::read(root.join(source::ARCHIVE).join("AGENTS.md")).unwrap(),
        b"local project notes\r\n"
    );
    let stored = beads.checkout_export(signal).await.unwrap();
    assert_eq!(stored.len(), 4);
    assert!(stored.contains_key(&native));
    let child = &stored[&task_id(&beads.prefix(), child_id)];
    assert_eq!(child["status"], "blocked");
    assert_eq!(child["comment_count"], 1);
    assert_eq!(child["dependencies"].as_array().unwrap().len(), 2);
    assert_eq!(child["metadata"][PROVENANCE]["id"], child_id);
}
