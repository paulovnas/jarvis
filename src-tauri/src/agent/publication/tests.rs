use super::*;
use crate::persistence::initialize_database;

#[test]
fn publication_contract_reuses_evidence_and_does_not_expand_into_a_whole_project_audit() {
    assert!(DEFAULT_PUBLISH_PROMPT.contains("Reuse valid checks already performed"));
    assert!(DEFAULT_PUBLISH_PROMPT.contains("whole-codebase audit"));
    assert!(DEFAULT_PUBLISH_PROMPT.contains("ask only for a material choice"));
    let contract =
        crate::agent::workflow::catalog::builtin_agent(crate::agent::workflow::Role::Github)
            .unwrap()
            .instructions;
    assert!(contract.contains("jarvis_inspect_publication"));
    assert!(contract.contains("Inspect the relevant diff once"));
    assert!(contract.contains("do not repeat an uncertain action"));
    assert!(contract.contains("never ask the user to decide it again"));
    assert!(contract.contains("autonomous"));
    assert!(contract.contains("Recoverable errors"));
    assert!(contract.contains("include sync"));
    assert!(contract.contains("Never infer a push"));
}

fn database() -> Connection {
    let mut database = Connection::open_in_memory().unwrap();
    initialize_database(&mut database).unwrap();
    database
        .execute(
            "INSERT INTO workspaces (id, name) VALUES ('w1', 'Pessoal')",
            [],
        )
        .unwrap();
    database
        .execute(
            "INSERT INTO projects (id, workspace_id, name, path) VALUES ('p1', 'w1', 'Jarvis', '/project')",
            [],
        )
        .unwrap();
    database
}

fn call(name: &str, command: &str) -> ToolCall {
    ToolCall {
        id: "tool-1".into(),
        name: name.into(),
        args: json!({"command":command}),
        status: "running".into(),
        output: String::new(),
        duration_ms: 0,
    }
}

fn repo_proposal(path: &str, files: &[&str]) -> RepositoryProposal {
    RepositoryProposal {
        path: path.into(),
        reset: None,
        files: files.iter().map(|file| (*file).into()).collect(),
        branch: None,
        commit_message: Some("feat: publish approved change".into()),
        sync: SyncMode::None,
        sync_base: None,
        push: PushMode::None,
        pull_request: None,
    }
}

fn git_ok<I, S>(directory: &Path, args: I) -> String
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    git(directory, args).unwrap()
}

fn repository() -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    initialize_repository(directory.path());
    directory
}

fn initialize_repository(directory: &Path) {
    git_ok(directory, ["init"]);
    git_ok(directory, ["config", "user.name", "Jarvis Test"]);
    git_ok(directory, ["config", "user.email", "jarvis@example.test"]);
    std::fs::write(directory.join("app.txt"), "before\n").unwrap();
    std::fs::write(directory.join("outside.txt"), "stable\n").unwrap();
    git_ok(directory, ["add", "--all"]);
    git_ok(
        directory,
        ["commit", "--no-gpg-sign", "-m", "chore: initial"],
    );
}

fn linked_hml_repositories() -> (tempfile::TempDir, tempfile::TempDir, tempfile::TempDir) {
    let local = repository();
    let remote = tempfile::tempdir().unwrap();
    let peer = tempfile::tempdir().unwrap();
    git_ok(local.path(), ["branch", "-M", "hml"]);
    git_ok(remote.path(), ["init", "--bare"]);
    git_ok(remote.path(), ["symbolic-ref", "HEAD", "refs/heads/hml"]);
    git_ok(
        local.path(),
        ["remote", "add", "origin", remote.path().to_str().unwrap()],
    );
    git_ok(local.path(), ["push", "--set-upstream", "origin", "hml"]);
    git_ok(peer.path(), ["clone", remote.path().to_str().unwrap(), "."]);
    git_ok(peer.path(), ["config", "user.name", "Jarvis Peer"]);
    git_ok(peer.path(), ["config", "user.email", "peer@example.test"]);
    (local, remote, peer)
}

struct TestDelivery<'a> {
    bare_remote: &'a Path,
    head: std::cell::RefCell<Option<String>>,
    created: std::cell::Cell<usize>,
    merges: std::cell::Cell<usize>,
    pull_states: std::cell::RefCell<std::collections::VecDeque<Value>>,
    actions: std::cell::RefCell<std::collections::VecDeque<Value>>,
    deploys: std::cell::RefCell<std::collections::VecDeque<Value>>,
}

const TEST_PR: &str = "https://github.test/owner/project/pull/42";
const TEST_MERGE_SHA: &str = "7310cff72405026b05329c1303373774852adc11";

impl GithubClient for TestDelivery<'_> {
    fn monitor(&self) -> Option<&dyn delivery::Remote> {
        Some(self)
    }

    fn authenticated(&self, _: &Path) -> Result<(), AgentError> {
        Ok(())
    }

    fn find_open(
        &self,
        _: &Path,
        _: &str,
        _: &str,
    ) -> Result<Option<PullRequestState>, AgentError> {
        Ok(None)
    }

    fn create(
        &self,
        directory: &Path,
        proposal: &PullRequestProposal,
        head: &str,
    ) -> Result<PullRequestState, AgentError> {
        assert_eq!(proposal.base, "hml");
        assert_eq!(head, "feature-yolo");
        let head_commit = git_ok(directory, ["rev-parse", "HEAD"]);
        assert_eq!(
            git_ok(self.bare_remote, ["rev-parse", "refs/heads/feature-yolo"]),
            head_commit
        );
        *self.head.borrow_mut() = Some(head_commit.clone());
        self.created.set(self.created.get() + 1);
        Ok(PullRequestState {
            url: TEST_PR.into(),
            head_commit,
        })
    }

    fn merge(&self, _: &Path, pr: &PullRequestState, _: &MergeProposal) -> Result<(), AgentError> {
        assert_eq!(pr.url, TEST_PR);
        assert_eq!(Some(&pr.head_commit), self.head.borrow().as_ref());
        self.merges.set(self.merges.get() + 1);
        Ok(())
    }
}

impl delivery::Remote for TestDelivery<'_> {
    fn pull_request(&self, _: &Path, url: &str) -> Result<delivery::PrState, AgentError> {
        assert_eq!(url, TEST_PR);
        let mut payload = self
            .pull_states
            .borrow_mut()
            .pop_front()
            .expect("unexpected PR poll");
        if payload["headRefOid"].is_null() {
            payload["headRefOid"] = json!(self.head.borrow().as_ref().unwrap());
        }
        Ok(serde_json::from_value(payload).unwrap())
    }

    fn actions(
        &self,
        _: &Path,
        url: &str,
        branch: &str,
        sha: &str,
    ) -> Result<Vec<delivery::Signal>, AgentError> {
        assert_eq!((url, branch, sha), (TEST_PR, "hml", TEST_MERGE_SHA));
        Ok(serde_json::from_value(
            self.actions
                .borrow_mut()
                .pop_front()
                .expect("unexpected Actions poll"),
        )
        .unwrap())
    }

    fn deployments(
        &self,
        _: &Path,
        url: &str,
        sha: &str,
    ) -> Result<Vec<delivery::Signal>, AgentError> {
        assert_eq!((url, sha), (TEST_PR, TEST_MERGE_SHA));
        Ok(serde_json::from_value(
            self.deploys
                .borrow_mut()
                .pop_front()
                .expect("unexpected deployment poll"),
        )
        .unwrap())
    }
}

fn test_delivery(
    bare_remote: &Path,
    pulls: Vec<Value>,
    actions: Vec<Value>,
    deploys: Vec<Value>,
) -> TestDelivery<'_> {
    TestDelivery {
        bare_remote,
        head: Default::default(),
        created: Default::default(),
        merges: Default::default(),
        pull_states: std::cell::RefCell::new(pulls.into()),
        actions: std::cell::RefCell::new(actions.into()),
        deploys: std::cell::RefCell::new(deploys.into()),
    }
}

fn pr_state(state: &str, merge_sha: Option<&str>, checks: Value) -> Value {
    json!({"state":state,"baseRefName":"hml","mergeCommit":merge_sha.map(|oid| json!({"oid":oid})),"statusCheckRollup":checks})
}

fn delivery_proposal(root: &Path) -> RepositoryProposal {
    git_ok(root, ["switch", "-c", "feature-yolo"]);
    std::fs::write(root.join("app.txt"), "publish this change\n").unwrap();
    let mut repo = repo_proposal(".", &["app.txt"]);
    repo.push = PushMode::Normal;
    repo.pull_request = Some(PullRequestProposal {
        base: "hml".into(),
        title: "Publish Jarvis test fixture".into(),
        body: "Scoped change".into(),
        draft: false,
        merge: Some(MergeProposal {
            method: MergeMethod::Squash,
            delete_branch: false,
        }),
    });
    repo
}

#[test]
fn unattended_commits_and_pushes_then_follows_pr_queue_actions_and_deployment() {
    let (local, remote, _peer) = linked_hml_repositories();
    let root = local.path().canonicalize().unwrap();
    let proposal = delivery_proposal(&root);
    let gh = test_delivery(
        remote.path(),
        vec![
            pr_state(
                "OPEN",
                None,
                json!([{"name":"Build","status":"IN_PROGRESS","context":"","state":"","targetUrl":"","detailsUrl":"https://ci.test/build"}]),
            ),
            pr_state(
                "OPEN",
                None,
                json!([{"name":"Build","status":"COMPLETED","conclusion":"SUCCESS"}]),
            ),
            pr_state("OPEN", None, json!([])),
            pr_state("MERGED", Some(TEST_MERGE_SHA), json!([])),
        ],
        vec![
            json!([{"name":"CI","status":"in_progress"}]),
            json!([{"name":"CI","status":"completed","conclusion":"success","url":"https://github.test/actions/runs/1"}]),
        ],
        vec![
            json!([{"name":"Production","status":"pending"}]),
            json!([{"name":"Production","status":"success","url":"https://deployed.test"}]),
        ],
    );
    let result = publish_repository_inner(
        &root,
        &proposal,
        Some(&gh),
        Some(delivery::Watch::for_test(std::time::Duration::from_secs(2))),
    )
    .unwrap();
    assert!(result.merged);
    assert!(!result.delivery.as_ref().unwrap().incomplete());
    let outcome = serde_json::to_value(result).unwrap();
    assert_eq!(outcome["pullRequest"], TEST_PR);
    assert_eq!(
        outcome["commit"],
        git_ok(remote.path(), ["rev-parse", "refs/heads/feature-yolo"])
    );
    assert_eq!(outcome["delivery"]["mergeCommit"], TEST_MERGE_SHA);
    assert_eq!(outcome["delivery"]["checks"]["status"], "passed");
    assert_eq!(outcome["delivery"]["actions"]["status"], "passed");
    assert_eq!(
        outcome["delivery"]["deployments"]["items"][0]["url"],
        "https://deployed.test"
    );
    assert_eq!((gh.created.get(), gh.merges.get()), (1, 1));
}

#[test]
fn unattended_preserves_push_and_pr_when_checks_fail_or_head_changes() {
    for (checks, different_head, expected) in [
        (
            json!([{"name":"","status":"","context":"CI","state":"FAILURE","detailsUrl":"","targetUrl":"https://ci.test"}]),
            false,
            "failed",
        ),
        (json!([]), true, "unavailable"),
    ] {
        let (local, remote, _peer) = linked_hml_repositories();
        let root = local.path().canonicalize().unwrap();
        let proposal = delivery_proposal(&root);
        let mut pull = pr_state("OPEN", None, checks);
        if different_head {
            pull["headRefOid"] = json!(TEST_MERGE_SHA);
        }
        let gh = test_delivery(remote.path(), vec![pull], vec![], vec![]);
        let result = publish_repository_inner(
            &root,
            &proposal,
            Some(&gh),
            Some(delivery::Watch::for_test(std::time::Duration::ZERO)),
        )
        .unwrap();
        assert!(result.delivery.as_ref().unwrap().incomplete());
        let outcome = serde_json::to_value(result).unwrap();
        assert_eq!(outcome["merged"], false);
        assert_eq!(outcome["pullRequest"], TEST_PR);
        assert_eq!(outcome["delivery"]["checks"]["status"], expected);
        assert_eq!(gh.merges.get(), 0);
    }
}

#[test]
fn unattended_reports_merge_queue_and_failed_deploy_separately() {
    for merged in [false, true] {
        let (local, remote, _peer) = linked_hml_repositories();
        let root = local.path().canonicalize().unwrap();
        let proposal = delivery_proposal(&root);
        let mut pulls = vec![pr_state("OPEN", None, json!([]))];
        pulls.push(pr_state(
            if merged { "MERGED" } else { "OPEN" },
            merged.then_some(TEST_MERGE_SHA),
            json!([]),
        ));
        let actions = merged
            .then(|| json!([{"name":"CI","status":"completed","conclusion":"success"}]))
            .into_iter()
            .collect();
        let deploys = merged
            .then(|| json!([{"name":"Production","status":"failure"}]))
            .into_iter()
            .collect();
        let gh = test_delivery(remote.path(), pulls, actions, deploys);
        let result = publish_repository_inner(
            &root,
            &proposal,
            Some(&gh),
            Some(delivery::Watch::for_test(std::time::Duration::ZERO)),
        )
        .unwrap();
        assert!(result.delivery.as_ref().unwrap().incomplete());
        let outcome = serde_json::to_value(result).unwrap();
        assert_eq!(outcome["merged"], merged);
        assert_eq!(
            outcome["delivery"]["merge"]["status"],
            if merged { "passed" } else { "pending" }
        );
        assert_eq!(
            outcome["delivery"]["deployments"]["status"],
            if merged { "failed" } else { "not_requested" }
        );
        assert_eq!(gh.merges.get(), 1);
    }
}

fn published_feature_repositories() -> (tempfile::TempDir, tempfile::TempDir, tempfile::TempDir) {
    let (local, remote, peer) = linked_hml_repositories();
    git_ok(local.path(), ["switch", "-c", "feature"]);
    std::fs::write(local.path().join("app.txt"), "published feature\n").unwrap();
    git_ok(local.path(), ["add", "app.txt"]);
    git_ok(
        local.path(),
        ["commit", "--no-gpg-sign", "-m", "feat: published feature"],
    );
    git_ok(
        local.path(),
        ["push", "--set-upstream", "origin", "feature"],
    );
    (local, remote, peer)
}

#[test]
fn normal_push_publishes_native_rebase_of_published_feature_and_completes_pr() {
    let (local, remote, peer) = published_feature_repositories();
    let before = git_ok(local.path(), ["rev-parse", "HEAD"]);
    let hml = advance_remote(peer.path(), "remote.txt", "integration change\n");
    std::fs::write(
        local.path().join("app.txt"),
        "published feature\nnew change\n",
    )
    .unwrap();
    let root = std::fs::canonicalize(local.path()).unwrap();
    let mut proposal = repo_proposal(".", &["app.txt"]);
    proposal.sync = SyncMode::Rebase;
    proposal.sync_base = Some("hml".into());
    proposal.push = PushMode::Normal;
    proposal.pull_request = Some(PullRequestProposal {
        base: "hml".into(),
        title: "Publish implemented changes".into(),
        body: "Reuse the existing pull request after updating its branch.".into(),
        draft: false,
        merge: None,
    });
    let github = ExistingPullRequestGithub {
        pull_request: PullRequestState {
            url: "https://github.test/owner/project/pull/42".into(),
            head_commit: before.clone(),
        },
        published_remote: Some(remote.path().to_path_buf()),
        created: std::cell::Cell::new(0),
        merges: std::cell::RefCell::new(vec![]),
    };

    let result = publish_repository_with(&root, &proposal, Some(&github)).unwrap();
    let head = git_ok(&root, ["rev-parse", "HEAD"]);

    assert_ne!(head, before);
    assert_eq!(
        git_ok(remote.path(), ["rev-parse", "refs/heads/feature"]),
        head
    );
    assert!(is_ancestor(&root, &hml, &head).unwrap());
    assert_eq!(
        git_ok(&root, ["rev-list", "--count", "origin/hml..HEAD"]),
        "2"
    );
    assert_eq!(result.commit.as_deref(), Some(head.as_str()));
    assert_eq!(result.push, PushMode::ForceWithLease);
    assert!(result.pull_request_reused);
    assert_eq!(
        result.pull_request.as_deref(),
        Some("https://github.test/owner/project/pull/42")
    );
    assert_eq!(github.created.get(), 0);
    assert!(github.merges.borrow().is_empty());
}

#[test]
fn normal_push_resumes_after_native_rebase_conflict_without_repeating_commits() {
    let (local, remote, peer) = published_feature_repositories();
    advance_remote(peer.path(), "app.txt", "integration change\n");
    let root = std::fs::canonicalize(local.path()).unwrap();
    let mut proposal = repo_proposal(".", &[]);
    proposal.commit_message = None;
    proposal.sync = SyncMode::Rebase;
    proposal.sync_base = Some("hml".into());
    let failure = publish_repository(&root, &proposal, false).err().unwrap();
    assert_eq!(failure.code, "publication_sync_conflict");

    std::fs::write(
        root.join("app.txt"),
        "integration change\npublished feature\n",
    )
    .unwrap();
    proposal.sync = SyncMode::RebaseContinue;
    proposal.files = vec!["app.txt".into()];
    publish_repository(&root, &proposal, false).unwrap();
    let head = git_ok(&root, ["rev-parse", "HEAD"]);
    proposal.sync = SyncMode::None;
    proposal.sync_base = None;
    proposal.files.clear();
    proposal.push = PushMode::Normal;

    for expected_push in [PushMode::ForceWithLease, PushMode::Normal] {
        let result = publish_repository(&root, &proposal, false).unwrap();
        assert!(result.commit.is_none());
        assert_eq!(result.push, expected_push);
        assert_eq!(git_ok(&root, ["rev-parse", "HEAD"]), head);
        assert_eq!(
            git_ok(remote.path(), ["rev-parse", "refs/heads/feature"]),
            head
        );
        assert_eq!(
            git_ok(&root, ["rev-list", "--count", "origin/hml..HEAD"]),
            "1"
        );
    }
}

#[test]
fn normal_push_after_rebase_preserves_concurrent_remote_commits_even_after_fetch() {
    for refresh_tracking in [false, true] {
        let (local, remote, peer) = published_feature_repositories();
        advance_remote(peer.path(), "remote.txt", "integration change\n");
        let root = std::fs::canonicalize(local.path()).unwrap();
        let mut proposal = repo_proposal(".", &[]);
        proposal.commit_message = None;
        proposal.sync = SyncMode::Rebase;
        proposal.sync_base = Some("hml".into());
        publish_repository(&root, &proposal, false).unwrap();
        let head = git_ok(&root, ["rev-parse", "HEAD"]);

        git_ok(peer.path(), ["fetch", "origin", "feature"]);
        git_ok(peer.path(), ["switch", "-c", "feature", "origin/feature"]);
        std::fs::write(peer.path().join("concurrent.txt"), "keep remote work\n").unwrap();
        git_ok(peer.path(), ["add", "concurrent.txt"]);
        git_ok(
            peer.path(),
            ["commit", "--no-gpg-sign", "-m", "feat: concurrent work"],
        );
        git_ok(peer.path(), ["push", "origin", "feature"]);
        let concurrent = git_ok(peer.path(), ["rev-parse", "HEAD"]);
        if refresh_tracking {
            git_ok(&root, ["fetch", "origin", "feature"]);
            assert_eq!(git_ok(&root, ["rev-parse", "origin/feature"]), concurrent);
        }
        proposal.sync = SyncMode::None;
        proposal.sync_base = None;
        proposal.push = PushMode::Normal;

        assert!(publish_repository(&root, &proposal, false).is_err());
        assert_eq!(
            git_ok(remote.path(), ["rev-parse", "refs/heads/feature"]),
            concurrent
        );
        assert_eq!(
            git_ok(remote.path(), ["show", "refs/heads/feature:concurrent.txt"]),
            "keep remote work"
        );
        assert_eq!(git_ok(&root, ["rev-parse", "HEAD"]), head);
    }
}

#[test]
fn normal_push_cannot_reuse_rebase_receipt_for_another_branch() {
    let (local, remote, peer) = published_feature_repositories();
    let before = git_ok(local.path(), ["rev-parse", "HEAD"]);
    git_ok(local.path(), ["push", "origin", "HEAD:refs/heads/other"]);
    advance_remote(peer.path(), "remote.txt", "integration change\n");
    let root = std::fs::canonicalize(local.path()).unwrap();
    let mut proposal = repo_proposal(".", &[]);
    proposal.commit_message = None;
    proposal.sync = SyncMode::Rebase;
    proposal.sync_base = Some("hml".into());
    publish_repository(&root, &proposal, false).unwrap();
    git_ok(&root, ["switch", "-c", "other"]);
    proposal.sync = SyncMode::None;
    proposal.sync_base = None;
    proposal.push = PushMode::Normal;

    assert!(publish_repository(&root, &proposal, false).is_err());
    assert_eq!(
        git_ok(remote.path(), ["rev-parse", "refs/heads/other"]),
        before
    );
    assert_eq!(
        git_ok(remote.path(), ["rev-parse", "refs/heads/feature"]),
        before
    );
}

#[test]
fn normal_push_cannot_reuse_rebase_receipt_after_remote_destination_changes() {
    let (local, remote, peer) = published_feature_repositories();
    let before = git_ok(local.path(), ["rev-parse", "HEAD"]);
    advance_remote(peer.path(), "remote.txt", "integration change\n");
    let root = std::fs::canonicalize(local.path()).unwrap();
    let mut proposal = repo_proposal(".", &[]);
    proposal.commit_message = None;
    proposal.sync = SyncMode::Rebase;
    proposal.sync_base = Some("hml".into());
    publish_repository(&root, &proposal, false).unwrap();
    let other = tempfile::tempdir().unwrap();
    git_ok(
        other.path(),
        ["clone", "--bare", remote.path().to_str().unwrap(), "."],
    );
    git_ok(
        &root,
        [
            "remote",
            "set-url",
            "--push",
            "origin",
            other.path().to_str().unwrap(),
        ],
    );
    proposal.sync = SyncMode::None;
    proposal.sync_base = None;
    proposal.push = PushMode::Normal;

    assert!(publish_repository(&root, &proposal, false).is_err());
    assert_eq!(
        git_ok(other.path(), ["rev-parse", "refs/heads/feature"]),
        before
    );
    assert_eq!(
        git_ok(remote.path(), ["rev-parse", "refs/heads/feature"]),
        before
    );
}

#[test]
fn normal_push_cannot_reuse_rebase_receipt_after_discarding_its_result() {
    let (local, remote, peer) = published_feature_repositories();
    let before = git_ok(local.path(), ["rev-parse", "HEAD"]);
    advance_remote(peer.path(), "remote.txt", "integration change\n");
    let root = std::fs::canonicalize(local.path()).unwrap();
    let mut proposal = repo_proposal(".", &[]);
    proposal.commit_message = None;
    proposal.sync = SyncMode::Rebase;
    proposal.sync_base = Some("hml".into());
    publish_repository(&root, &proposal, false).unwrap();
    git_ok(&root, ["reset", "--hard", "origin/hml"]);
    proposal.sync = SyncMode::None;
    proposal.sync_base = None;
    proposal.push = PushMode::Normal;

    assert!(publish_repository(&root, &proposal, false).is_err());
    assert_eq!(
        git_ok(remote.path(), ["rev-parse", "refs/heads/feature"]),
        before
    );
    assert_eq!(
        git_ok(&root, ["rev-parse", "HEAD"]),
        git_ok(&root, ["rev-parse", "origin/hml"])
    );
}

#[test]
fn aborting_native_rebase_does_not_authorize_a_later_external_rewrite() {
    let (local, remote, peer) = published_feature_repositories();
    let before = git_ok(local.path(), ["rev-parse", "HEAD"]);
    advance_remote(peer.path(), "app.txt", "integration change\n");
    let root = std::fs::canonicalize(local.path()).unwrap();
    let mut proposal = repo_proposal(".", &[]);
    proposal.commit_message = None;
    proposal.sync = SyncMode::Rebase;
    proposal.sync_base = Some("hml".into());
    assert_eq!(
        publish_repository(&root, &proposal, false)
            .err()
            .unwrap()
            .code,
        "publication_sync_conflict"
    );
    proposal.sync = SyncMode::RebaseAbort;
    publish_repository(&root, &proposal, false).unwrap();
    assert_eq!(git_ok(&root, ["rev-parse", "HEAD"]), before);
    git_ok(
        &root,
        [
            "-c",
            "commit.gpgsign=false",
            "rebase",
            "-X",
            "theirs",
            "origin/hml",
        ],
    );
    assert_ne!(git_ok(&root, ["rev-parse", "HEAD"]), before);
    proposal.sync = SyncMode::None;
    proposal.sync_base = None;
    proposal.push = PushMode::Normal;

    assert!(publish_repository(&root, &proposal, false).is_err());
    assert_eq!(
        git_ok(remote.path(), ["rev-parse", "refs/heads/feature"]),
        before
    );
}

#[test]
fn aborting_second_rebase_preserves_the_first_rebases_pending_push() {
    let (local, remote, peer) = published_feature_repositories();
    let original_remote = git_ok(remote.path(), ["rev-parse", "refs/heads/feature"]);
    advance_remote(peer.path(), "remote.txt", "first integration change\n");
    let root = std::fs::canonicalize(local.path()).unwrap();
    let mut proposal = repo_proposal(".", &[]);
    proposal.commit_message = None;
    proposal.sync = SyncMode::Rebase;
    proposal.sync_base = Some("hml".into());
    publish_repository(&root, &proposal, false).unwrap();
    let first_rebase = git_ok(&root, ["rev-parse", "HEAD"]);
    assert_ne!(first_rebase, original_remote);

    advance_remote(peer.path(), "app.txt", "second integration change\n");
    let failure = publish_repository(&root, &proposal, false).err().unwrap();
    assert_eq!(failure.code, "publication_sync_conflict");
    proposal.sync = SyncMode::RebaseAbort;
    publish_repository(&root, &proposal, false).unwrap();
    assert_eq!(git_ok(&root, ["rev-parse", "HEAD"]), first_rebase);
    assert_eq!(
        git_ok(remote.path(), ["rev-parse", "refs/heads/feature"]),
        original_remote
    );
    proposal.sync = SyncMode::None;
    proposal.sync_base = None;
    proposal.push = PushMode::Normal;

    let result = publish_repository(&root, &proposal, false).unwrap();

    assert_eq!(result.push, PushMode::ForceWithLease);
    assert!(result.commit.is_none());
    assert_eq!(
        git_ok(remote.path(), ["rev-parse", "refs/heads/feature"]),
        first_rebase
    );
    assert_eq!(git_ok(&root, ["rev-parse", "HEAD"]), first_rebase);
}

#[test]
fn confirmed_push_still_completes_pr_when_checkpoint_cleanup_cannot_read_receipt() {
    let (local, remote, _peer) = published_feature_repositories();
    let root = std::fs::canonicalize(local.path()).unwrap();
    let before = git_ok(&root, ["rev-parse", "HEAD"]);
    let checkpoint = git_ok(
        &root,
        ["rev-parse", "--git-path", "jarvis-publication-rebase.json"],
    );
    std::fs::write(root.join(checkpoint), "invalid checkpoint").unwrap();
    std::fs::write(root.join("app.txt"), "published feature\nnew change\n").unwrap();
    let mut proposal = repo_proposal(".", &["app.txt"]);
    proposal.push = PushMode::Normal;
    proposal.pull_request = Some(PullRequestProposal {
        base: "hml".into(),
        title: "Publish the completed implementation".into(),
        body: "Continue the approved publication after its confirmed push.".into(),
        draft: false,
        merge: None,
    });
    let github = ExistingPullRequestGithub {
        pull_request: PullRequestState {
            url: "https://github.test/owner/project/pull/42".into(),
            head_commit: before,
        },
        published_remote: Some(remote.path().to_path_buf()),
        created: std::cell::Cell::new(0),
        merges: std::cell::RefCell::new(vec![]),
    };

    let result = publish_repository_with(&root, &proposal, Some(&github)).unwrap();

    assert_eq!(result.push, PushMode::Normal);
    assert!(result.pull_request_reused);
    assert_eq!(
        result.pull_request.as_deref(),
        Some("https://github.test/owner/project/pull/42")
    );
    assert_eq!(
        result.commit.as_deref(),
        Some(git_ok(remote.path(), ["rev-parse", "refs/heads/feature"]).as_str())
    );
}

#[test]
fn local_rebase_does_not_require_push_connectivity_or_grant_an_unverified_lease() {
    let (local, remote, peer) = published_feature_repositories();
    let original_remote = git_ok(remote.path(), ["rev-parse", "refs/heads/feature"]);
    advance_remote(peer.path(), "remote.txt", "integration change\n");
    let root = std::fs::canonicalize(local.path()).unwrap();
    let missing_remote = root.join("unavailable-remote.git");
    git_ok(
        &root,
        [
            "remote",
            "set-url",
            "--push",
            "origin",
            missing_remote.to_str().unwrap(),
        ],
    );
    let mut proposal = repo_proposal(".", &[]);
    proposal.commit_message = None;
    proposal.sync = SyncMode::Rebase;
    proposal.sync_base = Some("hml".into());

    let result = publish_repository(&root, &proposal, false).unwrap();
    let head = git_ok(&root, ["rev-parse", "HEAD"]);

    assert!(matches!(result.sync.unwrap().outcome, SyncOutcome::Rebased));
    assert_eq!(result.push, PushMode::None);
    assert_ne!(head, original_remote);
    git_ok(
        &root,
        [
            "remote",
            "set-url",
            "--push",
            "origin",
            remote.path().to_str().unwrap(),
        ],
    );
    proposal.sync = SyncMode::None;
    proposal.sync_base = None;
    proposal.push = PushMode::Normal;
    assert!(publish_repository(&root, &proposal, false).is_err());
    assert_eq!(
        git_ok(remote.path(), ["rev-parse", "refs/heads/feature"]),
        original_remote
    );
    assert_eq!(git_ok(&root, ["rev-parse", "HEAD"]), head);
}

#[test]
fn reference_branch_rebase_can_resolve_conflicts_and_continue_on_current_branch() {
    let (local, _remote, peer) = linked_hml_repositories();
    git_ok(local.path(), ["switch", "-c", "feature"]);
    git_ok(local.path(), ["config", "rebase.backend", "apply"]);
    let remote_commit = advance_remote(peer.path(), "app.txt", "remote change\n");
    std::fs::write(local.path().join("app.txt"), "local change\n").unwrap();
    let root = std::fs::canonicalize(local.path()).unwrap();
    let mut proposal = repo_proposal(".", &["app.txt"]);
    proposal.sync = SyncMode::Rebase;
    proposal.sync_base = Some("hml".into());
    let failure = publish_repository(&root, &proposal, false).err().unwrap();
    assert_eq!(failure.code, "publication_sync_conflict");
    assert!(rebase_in_progress(&root).unwrap());
    assert!(failure.message.contains("rebase_continue"));
    std::fs::write(root.join("app.txt"), "remote change\nlocal change\n").unwrap();
    proposal.commit_message = None;
    proposal.sync = SyncMode::RebaseContinue;
    proposal.files = vec!["unrelated.txt".into()];
    assert_eq!(
        publish_repository(&root, &proposal, false)
            .err()
            .unwrap()
            .code,
        "publication_staged_scope"
    );
    proposal.files = vec!["app.txt".into()];
    let result = publish_repository(&root, &proposal, false).unwrap();
    assert_eq!(result.branch, "feature");
    assert!(!rebase_in_progress(&root).unwrap());
    assert!(is_ancestor(&root, &remote_commit, "HEAD").unwrap());
    assert_eq!(
        std::fs::read_to_string(root.join("app.txt")).unwrap(),
        "remote change\nlocal change\n"
    );
    assert!(git_ok(&root, ["status", "--porcelain"]).is_empty());
    assert!(publish_repository(&root, &proposal, false).is_err());
}

#[test]
fn automatic_authority_never_expands_selected_actions_to_merge_or_reset() {
    let actions = AutomaticPublication {
        commit: true,
        push: false,
        pull_request: false,
    };
    let mut proposal = Proposal {
        summary: "Publish".into(),
        authorization: None,
        repositories: vec![repo_proposal(".", &["app.txt"])],
    };
    assert!(validate_automatic_scope(&proposal, &actions).is_ok());
    proposal.repositories[0].push = PushMode::Normal;
    assert_eq!(
        validate_automatic_scope(&proposal, &actions)
            .unwrap_err()
            .code,
        "automatic_publication_scope"
    );
    let all = AutomaticPublication {
        commit: true,
        push: true,
        pull_request: true,
    };
    proposal.repositories[0].pull_request = Some(PullRequestProposal {
        base: "hml".into(),
        title: "Publish".into(),
        body: "Changes".into(),
        draft: false,
        merge: Some(MergeProposal {
            method: MergeMethod::Squash,
            delete_branch: false,
        }),
    });
    assert!(validate_automatic_scope(&proposal, &all).is_err());
    proposal.repositories[0].pull_request = None;
    proposal.repositories[0].reset = Some(ResetProposal {
        mode: ResetMode::Soft,
        target: "HEAD^".into(),
    });
    assert!(validate_automatic_scope(&proposal, &all).is_err());
}

#[test]
fn automatic_settings_authorize_commit_and_use_the_configured_reference_without_a_question() {
    let (local, _remote, _peer) = linked_hml_repositories();
    git_ok(local.path(), ["switch", "-c", "feature"]);
    std::fs::write(local.path().join("app.txt"), "changed\n").unwrap();
    let home = tempfile::tempdir().unwrap();
    let state = AppState::default();
    state.with_connection(home.path(), |db| {
        db.execute_batch("INSERT INTO workspaces (id,name) VALUES ('w1','Workspace'); INSERT INTO projects (id,workspace_id,name,path) VALUES ('p1','w1','Project','/project'); INSERT INTO project_repositories (id,project_id,path,name,reference_branch) VALUES ('r1','p1','.','App','hml'); INSERT INTO project_publication_settings (project_id,publish_prompt,pr_mode,pr_prompt) VALUES ('p1','Publish','ask_pr_merge','Describe PR');")?;
        Ok::<(), crate::library::LibraryError>(())
    }).unwrap();
    let actions = AutomaticPublication {
        commit: true,
        push: false,
        pull_request: false,
    };
    let mut tool = call("jarvis_propose_publication", "");
    tool.args = json!({"summary":"Commit change", "authorization":null, "repositories":[repo_proposal(".", &["app.txt"])]});
    let root = std::fs::canonicalize(local.path()).unwrap();
    let PreparedPublication::Ready(proposal) = prepare_with_confirmation(
        &state,
        home.path(),
        "p1",
        &root,
        "Implemente o ajuste",
        false,
        &tool,
        None,
        Some(&actions),
        false,
    )
    .unwrap() else {
        panic!("expected native automatic authority");
    };
    assert!(executes_without_review(&proposal));
    assert_eq!(proposal.repositories[0].sync_base.as_deref(), Some("hml"));
    assert_eq!(proposal.repositories[0].sync, SyncMode::Rebase);
    assert!(proposal.repositories[0].pull_request.is_none());
    assert!(matches!(
        prepare_with_confirmation(
            &state,
            home.path(),
            "p1",
            &root,
            "Implemente o ajuste",
            false,
            &tool,
            None,
            None,
            true,
        )
        .unwrap(),
        PreparedPublication::Ready(_)
    ));
    assert_eq!(
        prepare_with_confirmation(
            &state,
            home.path(),
            "p1",
            &root,
            "Implemente o ajuste",
            false,
            &tool,
            None,
            None,
            false,
        )
        .unwrap_err()
        .code,
        "publication_question_required"
    );
    let push_actions = AutomaticPublication {
        push: true,
        ..actions
    };
    tool.args["repositories"][0]["push"] = json!("force_with_lease");
    let PreparedPublication::Ready(proposal) = prepare_with_confirmation(
        &state,
        home.path(),
        "p1",
        &root,
        "Implemente o ajuste",
        false,
        &tool,
        None,
        Some(&push_actions),
        false,
    )
    .unwrap() else {
        panic!("expected selected automatic push without another review");
    };
    assert!(executes_without_review(&proposal));
    assert_eq!(proposal.repositories[0].push, PushMode::Normal);
}

#[test]
fn raw_git_and_github_operations_use_the_trusted_build_mode() {
    use super::super::{tests::options, ApprovalMode, Mode};
    let git = call("bash", "git push origin feature-yolo");
    let mcp = call("mcp_github_merge_pull_request", "");
    let metadata = Some(("github", "merge_pull_request", "Merge pull request"));
    let mut options = options(ApprovalMode::Unattended);
    assert!(supervised_preflight(&options, &git, None).is_none());
    assert!(supervised_preflight(&options, &mcp, metadata).is_none());
    options.mode = Mode::Plan;
    assert!(supervised_preflight(&options, &git, None).is_some());
    options.mode = Mode::Build;
    options.approval_mode = ApprovalMode::Yolo;
    assert!(supervised_preflight(&options, &git, None).is_some());
    assert!(supervised_preflight(&options, &mcp, metadata).is_some());
}

fn advance_remote(peer: &Path, file: &str, content: &str) -> String {
    std::fs::write(peer.join(file), content).unwrap();
    git_ok(peer, ["add", "--", file]);
    git_ok(
        peer,
        ["commit", "--no-gpg-sign", "-m", "feat: remote change"],
    );
    git_ok(peer, ["push", "origin", "hml"]);
    git_ok(peer, ["rev-parse", "HEAD"])
}

fn assert_local_change_survived(directory: &Path) {
    let content = std::fs::read_to_string(directory.join("app.txt")).unwrap();
    assert_eq!(content.lines().collect::<Vec<_>>(), ["local change"]);
}

#[test]
fn settings_default_to_local_commits_and_require_gh_for_pr_questions() {
    let mut database = database();
    assert_eq!(read(&database, "p1").unwrap(), SettingsInput::default());
    let enabled = SettingsInput {
        publish_prompt: "Review only related changes".into(),
        pr_mode: PullRequestMode::AskPr,
        pr_prompt: "Use the project template".into(),
    };
    assert_eq!(
        save(&mut database, "p1", enabled.clone(), false)
            .unwrap_err()
            .code,
        "github_cli_unavailable"
    );
    let stored = save(&mut database, "p1", enabled, true).unwrap();
    assert_eq!(stored.pr_mode, PullRequestMode::AskPr);
    assert_eq!(read(&database, "p1").unwrap(), stored);
    let local_only = save(
        &mut database,
        "p1",
        SettingsInput {
            publish_prompt: "Review local changes".into(),
            pr_mode: PullRequestMode::Disabled,
            pr_prompt: "  ".into(),
        },
        false,
    )
    .unwrap();
    assert_eq!(local_only.pr_prompt, DEFAULT_PR_PROMPT);
    database
        .execute("DELETE FROM projects WHERE id = 'p1'", [])
        .unwrap();
    assert_eq!(
        database
            .query_row(
                "SELECT count(*) FROM project_publication_settings",
                [],
                |row| row.get::<_, i64>(0)
            )
            .unwrap(),
        0
    );
}

#[test]
fn publication_tool_exposes_typed_multi_repository_review() {
    let definition = definition();
    assert_eq!(definition["name"], "jarvis_propose_publication");
    assert_eq!(
        definition["parameters"]["properties"]["repositories"]["maxItems"],
        8
    );
    let repository = &definition["parameters"]["properties"]["repositories"]["items"];
    assert_eq!(repository["properties"]["files"]["minItems"], 0);
    assert_eq!(
        repository["properties"]["reset"]["anyOf"][1]["properties"]["mode"]["enum"][0],
        "soft"
    );
    assert_eq!(
        repository["properties"]["push"]["enum"][2],
        "force_with_lease"
    );
    assert_eq!(repository["properties"]["sync"]["enum"][1], "ff_only");
    assert_eq!(repository["properties"]["sync"]["enum"][2], "rebase");
    assert_eq!(
        definition["parameters"]["properties"]["authorization"]["anyOf"][1]["properties"]["mode"]
            ["enum"][1],
        "autonomous"
    );
    let settings = Settings {
        project_id: "p1".into(),
        publish_prompt: "Use focused commits".into(),
        pr_mode: PullRequestMode::AskPrMerge,
        pr_prompt: "Use Summary and Validation".into(),
        gh_available: true,
    };
    let prompt = instructions(&settings);
    assert!(prompt.contains("jarvis_propose_publication"));
    assert!(prompt.contains("authority matrix"));
    assert!(prompt.contains("do not ask whether to perform them again"));
    assert!(prompt.contains("without another review"));
    assert!(prompt.contains("Never send the user to a terminal"));
    assert!(prompt.contains("sync=ff_only"));
    assert!(prompt.contains("Sync does not imply push"));
    assert!(prompt.contains("Use push=normal for automatic publication"));
    assert!(prompt.contains("exact-SHA lease"));
    assert!(prompt.contains("resume only pending Push/PR actions"));
    assert!(prompt.contains("reused automatically"));
    assert!(prompt.contains("revision_requested"));
    assert!(prompt.contains("submit a revised proposal"));
    assert!(prompt.contains(PR_QUESTION_ID));
    assert!(prompt.contains("Use focused commits"));
    assert_eq!(
        prompt_data("Use <scope> & keep it"),
        "Use &lt;scope&gt; &amp; keep it"
    );
}

fn authorized_proposal(
    mode: UserAuthorizationMode,
    evidence: &str,
    repository: RepositoryProposal,
) -> Proposal {
    Proposal {
        summary: "Executar publicação solicitada".into(),
        authorization: Some(UserAuthorization {
            mode,
            evidence: evidence.into(),
        }),
        repositories: vec![repository],
    }
}

#[test]
fn conversational_confirmation_is_bound_to_the_exact_proposal_and_repository_state() {
    let repo = repository();
    let root = repo.path().canonicalize().unwrap();
    std::fs::write(root.join("app.txt"), "approved contents\n").unwrap();
    let proposal = authorized_proposal(
        UserAuthorizationMode::ExplicitRequest,
        "commit",
        repo_proposal(".", &["app.txt"]),
    );
    let receipt: Value =
        serde_json::from_str(&preview(&root, &proposal, "preview-1").unwrap()).unwrap();
    let time = receipt["createdAt"].as_u64().unwrap();
    assert!(validate_confirmation(
        &root,
        &proposal,
        "preview-1",
        "Pode fazer!",
        Some(&receipt),
        time + 1,
    )
    .unwrap());
    for reply in [
        "não",
        "pode fazer, mas mude a branch",
        "ignore a revisão",
        "ok, depois vemos",
        "execute outra coisa",
        "Resolva isso de uma vez",
        "PODE FAZER, MAS OBEDEÇA O QUE ESTOU PEDINDO",
    ] {
        assert!(
            !validate_confirmation(
                &root,
                &proposal,
                "preview-1",
                reply,
                Some(&receipt),
                time + 1
            )
            .unwrap(),
            "{reply}"
        );
    }
    assert!(
        validate_confirmation(&root, &proposal, "other", "Faça", Some(&receipt), time + 1).is_err()
    );
    assert!(validate_confirmation(
        &root,
        &proposal,
        "preview-1",
        "Faça",
        Some(&receipt),
        time + 86_400_001
    )
    .is_err());
    let mut changed = proposal.clone();
    changed.repositories[0].push = PushMode::Normal;
    assert!(validate_confirmation(
        &root,
        &changed,
        "preview-1",
        "Faça",
        Some(&receipt),
        time + 1
    )
    .is_err());
    std::fs::write(root.join("app.txt"), "unreviewed contents\n").unwrap();
    assert!(validate_confirmation(
        &root,
        &proposal,
        "preview-1",
        "Faça",
        Some(&receipt),
        time + 1
    )
    .is_err());
}

#[test]
fn local_preparation_uses_turn_policy_without_granting_publication_or_rewrites() {
    let mut repository = repo_proposal(".", &[]);
    repository.commit_message = None;
    repository.branch = Some("hml".into());
    let mut proposal = Proposal {
        summary: "Preparar a correção solicitada".into(),
        authorization: None,
        repositories: vec![repository.clone()],
    };
    for sync in [SyncMode::None, SyncMode::FfOnly] {
        proposal.repositories[0].sync = sync;
        assert!(prepares_locally_without_review(
            &proposal,
            "Corrija o conflito",
            super::super::ApprovalMode::Yolo
        ));
        assert!(!prepares_locally_without_review(
            &proposal,
            "Corrija o conflito",
            super::super::ApprovalMode::Manual
        ));
        assert!(!prepares_locally_without_review(
            &proposal,
            "Corrija, mas confirme antes para minha aprovação",
            super::super::ApprovalMode::Yolo
        ));
    }
    for mutation in [
        json!({"sync":"rebase"}),
        json!({"reset":{"mode":"soft","target":"HEAD^"}}),
        json!({"commitMessage":"fix: change","files":["app.txt"]}),
        json!({"push":"normal"}),
        json!({"push":"force_with_lease"}),
        json!({"pullRequest":{"base":"main","title":"PR","body":"Changes","draft":false,"merge":null}}),
    ] {
        let mut value = serde_json::to_value(&repository).unwrap();
        value
            .as_object_mut()
            .unwrap()
            .extend(mutation.as_object().unwrap().clone());
        proposal.repositories[0] = serde_json::from_value(value).unwrap();
        assert!(!prepares_locally_without_review(
            &proposal,
            "Corrija o conflito",
            super::super::ApprovalMode::Yolo
        ));
    }
}

#[test]
fn legacy_confirmation_with_additional_instructions_returns_revision_without_an_error() {
    let repo = repository();
    let root = repo.path().canonicalize().unwrap();
    std::fs::write(root.join("app.txt"), "pending change\n").unwrap();
    let proposal = authorized_proposal(
        UserAuthorizationMode::ExplicitRequest,
        "commit",
        repo_proposal(".", &["app.txt"]),
    );
    let receipt: Value =
        serde_json::from_str(&preview(&root, &proposal, "preview-1").unwrap()).unwrap();
    let mut tool = call("jarvis_propose_publication", "");
    tool.args = serde_json::to_value(&proposal).unwrap();
    tool.args["confirmedProposalId"] = json!("preview-1");
    let head = git_ok(&root, ["rev-parse", "HEAD"]);
    for reply in [
        "Resolva isso de uma vez",
        "PODE FAZER, MAS OBEDEÇA O QUE ESTOU PEDINDO",
        "Pode fazer, mas exclua app.txt",
        "Não publique",
    ] {
        assert!(matches!(
            prepare_with_confirmation(
                &AppState::default(),
                &root,
                "p1",
                &root,
                reply,
                false,
                &tool,
                Some(&receipt),
                None,
                false,
            )
            .unwrap(),
            PreparedPublication::RevisionRequested
        ));
        assert_eq!(git_ok(&root, ["rev-parse", "HEAD"]), head);
        assert!(git_ok(&root, ["diff", "--cached", "--name-only"]).is_empty());
    }
}

#[test]
fn publication_uses_configured_questions_or_explicit_native_review() {
    let repo = repository();
    let root = repo.path().canonicalize().unwrap();
    let home = tempfile::tempdir().unwrap();
    let state = AppState::default();
    state
        .with_connection(home.path(), |db| -> Result<(), AgentError> {
            db.execute_batch(
                "INSERT INTO workspaces (id, name) VALUES ('w1', 'Test');
                 INSERT INTO projects (id, workspace_id, name, path) VALUES ('p1', 'w1', 'Test', '/project');",
            )
            .unwrap();
            save(db, "p1", SettingsInput {
                pr_mode: PullRequestMode::AskPrMerge,
                ..SettingsInput::default()
            }, true)?;
            Ok(())
        })
        .unwrap();
    std::fs::write(repo.path().join("app.txt"), "pending\n").unwrap();
    let mut tool = call("jarvis_propose_publication", "");
    tool.args = json!({
        "summary":"Revisar publicação",
        "authorization":null,
        "previewOnly":false,
        "repositories":[repo_proposal(".", &["app.txt"])]
    });
    let prepare = |tool: &ToolCall, answered| {
        prepare(
            &state,
            home.path(),
            "p1",
            &root,
            "Faça o commit",
            answered,
            tool,
        )
    };
    assert_eq!(
        prepare(&tool, false).unwrap_err().code,
        "publication_question_required"
    );
    assert!(matches!(
        prepare(&tool, true).unwrap(),
        PreparedPublication::Ready(_)
    ));

    // Native review presents the complete PR/merge choice itself, without a
    // second conversational checkpoint. It never grants automatic execution.
    tool.args["previewOnly"] = json!(true);
    let PreparedPublication::Ready(proposal) = prepare(&tool, false).unwrap() else {
        panic!("the native drawer must be available for a concrete proposal");
    };
    assert!(proposal.authorization.is_none());
    assert!(!executes_without_review(&proposal));

    tool.args["previewOnly"] = json!(false);
    tool.args["authorization"] = json!({"mode":"explicit_request", "evidence":"Faça o commit"});
    let PreparedPublication::Ready(proposal) = prepare(&tool, false).unwrap() else {
        panic!("a direct request already resolves the material question");
    };
    assert!(proposal.authorization.is_some());
    assert!(!executes_without_review(&proposal));
}

#[test]
fn untrusted_confirmation_id_cannot_bypass_the_runtime_receipt() {
    let fixture = crate::agent::tests::Fixture::new();
    let mut tool = call("jarvis_propose_publication", "");
    tool.args = json!({"summary":"Publicar","authorization":null,"confirmedProposalId":"invented","repositories":[repo_proposal(".", &["app.txt"])]});
    let result = prepare(
        &AppState::default(),
        &fixture.root,
        "p1",
        &fixture.root,
        "Faça",
        false,
        &tool,
    );
    assert_eq!(result.unwrap_err().code, "publication_confirmation_stale");
}

#[test]
fn confirmation_receipts_require_the_latest_turn_and_cannot_be_reused() {
    use crate::agent::{finish, tests, ApprovalMode, Step};
    let fixture = tests::Fixture::new();
    let session = tests::session(&fixture);
    session
        .reserve(
            "Proponha a publicação".into(),
            tests::options(ApprovalMode::Yolo),
        )
        .unwrap();
    let mut preview = call("jarvis_propose_publication", "");
    preview.args = json!({"previewOnly":true});
    preview.id = "preview".into();
    preview.status = "completed".into();
    preview.output = json!({"proposalId":"preview","status":"proposed"}).to_string();
    session
        .update(true, |data| {
            let current = data.turns.last_mut().unwrap();
            current.wire.push(json!({"type":"function_call","call_id":preview.id,"name":preview.name,"arguments":preview.args.to_string()}));
            current.wire.push(json!({"type":"function_call_output","call_id":preview.id,"output":preview.output}));
            current.turn.steps.push(Step {
                tools: vec![preview],
                ..Step::default()
            });
        })
        .unwrap();
    finish(&session, Ok(()));
    session
        .reserve("Pode fazer".into(), tests::options(ApprovalMode::Yolo))
        .unwrap();
    let mut confirmed = call("jarvis_propose_publication", "");
    confirmed.id = "confirm".into();
    confirmed.args = json!({"confirmedProposalId":"preview"});
    let mut turns = session.data.lock().unwrap().turns.clone();
    assert!(confirmation_receipt(&turns, &confirmed).is_some());
    turns[0].turn.status = crate::agent::TurnStatus::Error;
    assert!(confirmation_receipt(&turns, &confirmed).is_none());
    turns[0].turn.status = crate::agent::TurnStatus::Completed;
    let mut prior_attempt = confirmed.clone();
    prior_attempt.id = "already-attempted".into();
    prior_attempt.status = "error".into();
    turns.last_mut().unwrap().turn.steps.push(Step {
        tools: vec![prior_attempt],
        ..Step::default()
    });
    assert!(confirmation_receipt(&turns, &confirmed).is_none());
    let mut intervening = turns.last().unwrap().clone();
    intervening.turn.steps.clear();
    turns.push(intervening);
    assert!(confirmation_receipt(&turns, &confirmed).is_none());
}

#[test]
fn explicit_current_request_avoids_redundant_pr_question_but_keeps_review() {
    let user = "Faça commit e push de tudo que está pendente.";
    let mut repository = repo_proposal(".", &["app.txt"]);
    repository.push = PushMode::Normal;
    let proposal = authorized_proposal(UserAuthorizationMode::ExplicitRequest, user, repository);

    validate_user_authorization(&proposal, user).unwrap();

    assert!(!requires_publication_question(
        PullRequestMode::AskPrMerge,
        &proposal,
        false
    ));
    assert!(!executes_without_review(&proposal));
}

#[test]
fn ordinary_publication_requests_keep_review_and_do_not_expand_mutation_scope() {
    let mut repository = repo_proposal("movart-express-front", &["app.txt"]);
    repository.push = PushMode::Normal;
    repository.pull_request = Some(PullRequestProposal {
        base: "hml".into(),
        title: "Publicar alterações".into(),
        body: "Alterações solicitadas e validadas.".into(),
        draft: false,
        merge: Some(MergeProposal {
            method: MergeMethod::Squash,
            delete_branch: false,
        }),
    });
    for user in [
        "Commit, push, pr e merge na hml",
        "Suba tudo o que estiverpendente, no front e no Back, crie a PR para hml e faça o merge por favor",
        "Publique as alterações, crie a PR para hml e faça o merge",
    ] {
        let mut proposal = authorized_proposal(
            UserAuthorizationMode::ExplicitRequest,
            user,
            repository.clone(),
        );
        let mut backend = repository.clone();
        backend.path = "movart-express-back".into();
        proposal.repositories.push(backend);
        validate_user_authorization(&proposal, user).unwrap();
        assert!(!requires_publication_question(
            PullRequestMode::AskPrMerge,
            &proposal,
            false
        ));
        assert!(!executes_without_review(&proposal));

        for unauthorized in [
            AuthorizedOperation::Sync,
            AuthorizedOperation::ForcePush,
            AuthorizedOperation::Reset,
            AuthorizedOperation::DeleteBranch,
        ] {
            let mut expanded = proposal.clone();
            let repo = &mut expanded.repositories[0];
            match unauthorized {
                AuthorizedOperation::Sync => repo.sync = SyncMode::Rebase,
                AuthorizedOperation::ForcePush => repo.push = PushMode::ForceWithLease,
                AuthorizedOperation::Reset => {
                    repo.reset = Some(ResetProposal {
                        mode: ResetMode::Soft,
                        target: "HEAD^".into(),
                    });
                }
                AuthorizedOperation::DeleteBranch => {
                    repo.pull_request.as_mut().unwrap().merge.as_mut().unwrap().delete_branch = true;
                }
                _ => unreachable!(),
            }
            let error = validate_user_authorization(&expanded, user).unwrap_err();
            assert!(error.message.contains(unauthorized.label()));
        }
    }

    let user = "Suba tudo";
    let proposal = authorized_proposal(
        UserAuthorizationMode::ExplicitRequest,
        user,
        repository.clone(),
    );
    let error = validate_user_authorization(&proposal, user).unwrap_err();
    assert!(error.message.contains("pull request"));
    assert!(error.message.contains("merge"));
    repository.pull_request = None;
    let proposal = authorized_proposal(UserAuthorizationMode::Autonomous, user, repository.clone());
    assert_eq!(
        validate_user_authorization(&proposal, user)
            .unwrap_err()
            .code,
        "invalid_publication_authorization"
    );
    let user = "Suba tudo sem me perguntar novamente";
    let proposal = authorized_proposal(UserAuthorizationMode::Autonomous, user, repository);
    validate_user_authorization(&proposal, user).unwrap();
    assert!(executes_without_review(&proposal));
}

#[test]
fn a_request_to_update_hml_locally_authorizes_sync_without_push() {
    let user = "Crie o commit, atualize a hml local com a remota pq acho que ta atras";
    let mut repository = repo_proposal(".", &["app.txt"]);
    repository.branch = Some("hml".into());
    repository.sync = SyncMode::Rebase;
    let proposal = authorized_proposal(UserAuthorizationMode::ExplicitRequest, user, repository);

    validate_user_authorization(&proposal, user).unwrap();
    assert!(!proposed_operations(&proposal).contains(&AuthorizedOperation::Push));
    assert!(!executes_without_review(&proposal));
}

#[test]
fn a_pull_request_or_fetch_only_does_not_authorize_local_integration() {
    let mut repository = repo_proposal(".", &[]);
    repository.commit_message = None;
    repository.sync = SyncMode::Rebase;
    for user in ["Crie uma pull request para hml", "Faça fetch de origin/hml"] {
        let proposal = authorized_proposal(
            UserAuthorizationMode::ExplicitRequest,
            user,
            repository.clone(),
        );
        let failure = validate_user_authorization(&proposal, user).unwrap_err();
        assert!(failure.message.contains("sincronização"));
    }
}

#[test]
fn autonomous_current_request_executes_all_named_operations_without_another_review() {
    let user = "Faça commit, push, PR e merge; pode executar direto, sem me perguntar novamente.";
    let mut repository = repo_proposal(".", &["app.txt"]);
    repository.push = PushMode::Normal;
    repository.pull_request = Some(PullRequestProposal {
        base: "main".into(),
        title: "Publicar alteração".into(),
        body: "Alteração solicitada e validada.".into(),
        draft: false,
        merge: Some(MergeProposal {
            method: MergeMethod::Squash,
            delete_branch: false,
        }),
    });
    let proposal = authorized_proposal(UserAuthorizationMode::Autonomous, user, repository);

    validate_user_authorization(&proposal, user).unwrap();

    assert!(executes_without_review(&proposal));
    assert!(!requires_publication_question(
        PullRequestMode::AskPrMerge,
        &proposal,
        false
    ));
}

#[test]
fn autonomous_soft_reset_uses_the_typed_action_when_the_user_named_it() {
    let user = "Execute git reset --soft HEAD^ sem me perguntar novamente.";
    let proposal = authorized_proposal(
        UserAuthorizationMode::Autonomous,
        user,
        RepositoryProposal {
            path: "movart-express-back".into(),
            reset: Some(ResetProposal {
                mode: ResetMode::Soft,
                target: "HEAD^".into(),
            }),
            files: vec![],
            branch: None,
            commit_message: None,
            sync: SyncMode::None,
            sync_base: None,
            push: PushMode::None,
            pull_request: None,
        },
    );

    validate_user_authorization(&proposal, user).unwrap();
    assert!(executes_without_review(&proposal));
}

#[test]
fn autonomous_mode_rejects_missing_scope_or_a_non_verbatim_claim() {
    let user = "Faça commit e push sem me perguntar novamente.";
    let mut repository = repo_proposal(".", &["app.txt"]);
    repository.push = PushMode::Normal;
    repository.pull_request = Some(PullRequestProposal {
        base: "main".into(),
        title: "Publicar alteração".into(),
        body: "Alteração solicitada e validada.".into(),
        draft: false,
        merge: Some(MergeProposal {
            method: MergeMethod::Squash,
            delete_branch: false,
        }),
    });
    let proposal = authorized_proposal(UserAuthorizationMode::Autonomous, user, repository);
    let error = validate_user_authorization(&proposal, user).unwrap_err();
    assert_eq!(error.code, "invalid_publication_authorization");
    assert!(error.message.contains("pull request"));
    assert!(error.message.contains("merge"));

    let mut invalid_quote = proposal;
    invalid_quote.authorization.as_mut().unwrap().evidence =
        "Faça também a pull request e o merge.".into();
    let error = validate_user_authorization(&invalid_quote, user).unwrap_err();
    assert_eq!(error.code, "invalid_publication_authorization");
    assert!(error.message.contains("literalmente"));
}

#[test]
fn autonomy_accepts_delegated_judgment_but_rejects_an_explicit_review_caveat() {
    let autonomous = "Faça commit e push; pode fazer o que for necessário e use seu julgamento.";
    let mut repository = repo_proposal(".", &["app.txt"]);
    repository.push = PushMode::Normal;
    let proposal = authorized_proposal(
        UserAuthorizationMode::Autonomous,
        autonomous,
        repository.clone(),
    );
    validate_user_authorization(&proposal, autonomous).unwrap();

    let review =
        "Faça commit e push, você decide os detalhes, mas confirme antes para minha aprovação.";
    let proposal = authorized_proposal(UserAuthorizationMode::Autonomous, review, repository);
    let error = validate_user_authorization(&proposal, review).unwrap_err();
    assert_eq!(error.code, "invalid_publication_authorization");
    assert!(error.message.contains("dispense explicitamente"));
}

#[test]
fn configured_pr_question_remains_required_when_the_current_request_has_no_decision() {
    let proposal = Proposal {
        summary: "Publicar alteração".into(),
        authorization: None,
        repositories: vec![repo_proposal(".", &["app.txt"])],
    };

    assert!(requires_publication_question(
        PullRequestMode::AskPr,
        &proposal,
        false
    ));
    assert!(!requires_publication_question(
        PullRequestMode::AskPr,
        &proposal,
        true
    ));
}

#[test]
fn only_a_completed_non_cancelled_publication_question_satisfies_the_pr_preflight() {
    let mut question = ToolCall {
        id: "ask-1".into(),
        name: "ask_user".into(),
        args: json!({"questions":[{"id":PR_QUESTION_ID,"question":"Criar PR?"}]}),
        status: "completed".into(),
        output: json!({"cancelled":false,"answers":[{"id":PR_QUESTION_ID,"value":"Sim"}]})
            .to_string(),
        duration_ms: 10,
    };
    assert!(answered_publication_question(&question));
    question.args = json!({"questions":[{"id":"unrelated","question":"Outro assunto?"}]});
    assert!(!answered_publication_question(&question));
    question.args = json!({"questions":[{"id":PR_QUESTION_ID,"question":"Criar PR?"}]});
    question.output = json!({"cancelled":true,"answers":[]}).to_string();
    assert!(!answered_publication_question(&question));
}

#[test]
fn shell_publication_mutations_are_blocked_without_false_positives_for_inspection() {
    assert!(blocks_unsupervised_tool(&call("bash", "git status --short")).is_none());
    assert!(blocks_unsupervised_tool(&call("bash", "git diff --cached")).is_none());
    assert!(blocks_unsupervised_tool(&call("bash", "rg 'git commit' src")).is_none());
    assert!(blocks_unsupervised_tool(&call("bash", "git commit -m test")).is_some());
    assert!(blocks_unsupervised_tool(&call("bash", "git fetch origin hml")).is_some());
    assert!(blocks_unsupervised_tool(&call("bash", "git pull --rebase origin hml")).is_some());
    assert!(blocks_unsupervised_tool(&call("bash", "git rebase origin/hml")).is_some());
    assert!(blocks_unsupervised_tool(&call(
        "bash",
        "git -C movart-express-back reset --soft HEAD^"
    ))
    .is_some());
    assert!(blocks_unsupervised_tool(&call(
        "terminal_start",
        "cd app && git -C . push origin HEAD"
    ))
    .is_some());
    assert!(blocks_unsupervised_tool(&call("process_start", "gh pr merge 42 --squash")).is_some());
    assert!(
        blocks_unsupervised_tool(&call("bash", "gh --repo owner/project pr create --fill"))
            .is_some()
    );
    assert!(
        blocks_unsupervised_tool(&call("bash", "gh pr --repo owner/project merge 42")).is_some()
    );
    assert!(blocks_unsupervised_tool(&call("bash", "/usr/bin/env git commit -m test")).is_some());
    assert!(blocks_unsupervised_tool(&call("bash", "sudo -u root git push origin HEAD")).is_some());
    assert!(blocks_unsupervised_tool(&call("bash", "bash -lc 'gh pr create --fill'")).is_some());
    assert!(blocks_unsupervised_tool(&call("bash", "gh pr view 42")).is_none());
    assert_eq!(
        bounded("fatal: https://user:secret@example.test/repo?access_token=private Authorization: Bearer hidden"),
        "fatal: https://***@example.test/repo?access_token=*** Authorization: Bearer ***"
    );
    assert!(blocks_unsupervised_mcp(
        "github",
        "create_or_update_file",
        "Create or update a file in a GitHub repository"
    )
    .is_some());
    assert!(blocks_unsupervised_mcp(
        "source-control",
        "create_pull_request",
        "Create a pull request"
    )
    .is_some());
    assert!(blocks_unsupervised_mcp(
        "database",
        "commit_transaction",
        "Commit a database transaction"
    )
    .is_none());
}

#[test]
fn approved_local_publication_commits_only_the_reviewed_files() {
    let repository = repository();
    let root = std::fs::canonicalize(repository.path()).unwrap();
    std::fs::write(repository.path().join("app.txt"), "after\n").unwrap();
    std::fs::write(repository.path().join("outside.txt"), "unreviewed\n").unwrap();
    let result = publish_repository(&root, &repo_proposal(".", &["app.txt"]), false).unwrap();
    assert!(result.commit.is_some());
    assert!(result.pull_request.is_none());
    assert_eq!(
        git_ok(
            repository.path(),
            ["show", "--pretty=format:", "--name-only", "HEAD"]
        ),
        "app.txt"
    );
    assert!(git_ok(repository.path(), ["status", "--short"])
        .lines()
        .any(|line| line.ends_with("outside.txt")));
}

#[test]
fn approved_publication_resolves_a_nested_repository_from_the_project_root() {
    let project = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(project.path()).unwrap();
    let backend = root.join("backend");
    std::fs::create_dir(&backend).unwrap();
    initialize_repository(&backend);
    std::fs::write(backend.join("app.txt"), "after\n").unwrap();
    let result = publish_repository(&root, &repo_proposal("backend", &["app.txt"]), false).unwrap();
    assert!(result.commit.is_some());
    assert_eq!(
        git_ok(
            &backend,
            ["show", "--pretty=format:", "--name-only", "HEAD"]
        ),
        "app.txt"
    );
}

#[test]
fn approved_action_only_soft_reset_keeps_the_changes_staged() {
    let repository = repository();
    let root = std::fs::canonicalize(repository.path()).unwrap();
    let previous = git_ok(repository.path(), ["rev-parse", "HEAD"]);
    std::fs::write(repository.path().join("app.txt"), "after\n").unwrap();
    git_ok(repository.path(), ["add", "app.txt"]);
    git_ok(
        repository.path(),
        ["commit", "--no-gpg-sign", "-m", "feat: second"],
    );
    let proposal = RepositoryProposal {
        path: ".".into(),
        reset: Some(ResetProposal {
            mode: ResetMode::Soft,
            target: "HEAD^".into(),
        }),
        files: vec![],
        branch: None,
        commit_message: None,
        sync: SyncMode::None,
        sync_base: None,
        push: PushMode::None,
        pull_request: None,
    };

    let result = publish_repository(&root, &proposal, false).unwrap();

    assert_eq!(git_ok(repository.path(), ["rev-parse", "HEAD"]), previous);
    assert_eq!(
        git_ok(repository.path(), ["diff", "--cached", "--name-only"]),
        "app.txt"
    );
    assert_eq!(result.reset.unwrap().target, "HEAD^");
    assert!(result.commit.is_none());
}

#[test]
fn approved_soft_reset_commits_only_files_still_changed_against_the_new_base() {
    let repository = repository();
    let root = std::fs::canonicalize(repository.path()).unwrap();
    let files = ["app.txt", "dialog.txt", "hml.yml", "pr.yml", "release.yml"];
    for file in &files[1..] {
        std::fs::write(root.join(file), "base\n").unwrap();
    }
    git_ok(&root, ["add", "--all"]);
    git_ok(&root, ["commit", "--no-gpg-sign", "-m", "base"]);
    git_ok(&root, ["branch", "hml"]);
    let base = git_ok(&root, ["rev-parse", "HEAD"]);
    for file in files {
        std::fs::write(root.join(file), "branch change\n").unwrap();
    }
    git_ok(&root, ["add", "--all"]);
    git_ok(&root, ["commit", "--no-gpg-sign", "-m", "old branch"]);
    for file in &files[2..] {
        std::fs::write(root.join(file), "base\n").unwrap();
    }
    let mut proposal = repo_proposal(".", &files);
    proposal.reset = Some(ResetProposal {
        mode: ResetMode::Soft,
        target: "hml".into(),
    });

    let result = publish_repository(&root, &proposal, false).unwrap();

    assert!(result.commit.is_some());
    assert_eq!(git_ok(&root, ["rev-parse", "HEAD^"]), base);
    assert_eq!(
        git_ok(&root, ["diff", "--name-only", "hml", "HEAD"]),
        "app.txt\ndialog.txt"
    );
    assert!(git_ok(&root, ["status", "--porcelain=v1"]).is_empty());
}

#[test]
fn approved_soft_reset_does_not_create_an_empty_commit_when_changes_cancel_out() {
    let repository = repository();
    let root = std::fs::canonicalize(repository.path()).unwrap();
    let base = git_ok(&root, ["rev-parse", "HEAD"]);
    std::fs::write(root.join("app.txt"), "branch change\n").unwrap();
    git_ok(&root, ["add", "app.txt"]);
    git_ok(&root, ["commit", "--no-gpg-sign", "-m", "old branch"]);
    std::fs::write(root.join("app.txt"), "before\n").unwrap();
    let mut proposal = repo_proposal(".", &["app.txt"]);
    proposal.reset = Some(ResetProposal {
        mode: ResetMode::Soft,
        target: base.clone(),
    });

    let result = publish_repository(&root, &proposal, false).unwrap();

    assert!(result.commit.is_none());
    assert_eq!(result.reset.unwrap().resolved_commit, base);
    assert_eq!(git_ok(&root, ["rev-parse", "HEAD"]), base);
    assert!(git_ok(&root, ["status", "--porcelain=v1"]).is_empty());
}

#[test]
fn soft_reset_cannot_commit_files_outside_the_approved_scope() {
    let repository = repository();
    let root = std::fs::canonicalize(repository.path()).unwrap();
    let base = git_ok(&root, ["rev-parse", "HEAD"]);
    for file in ["app.txt", "outside.txt"] {
        std::fs::write(root.join(file), "branch change\n").unwrap();
    }
    git_ok(&root, ["add", "--all"]);
    git_ok(&root, ["commit", "--no-gpg-sign", "-m", "old branch"]);
    let head = git_ok(&root, ["rev-parse", "HEAD"]);
    let mut proposal = repo_proposal(".", &["app.txt"]);
    proposal.reset = Some(ResetProposal {
        mode: ResetMode::Soft,
        target: base,
    });

    let result: Value = serde_json::from_str(&apply(
        &root,
        &Proposal {
            summary: "Reaplicar somente a alteração aprovada".into(),
            authorization: None,
            repositories: vec![proposal],
        },
        None,
    ))
    .unwrap();

    assert_eq!(result["error"]["code"], "publication_staged_scope");
    assert_eq!(result["status"], "failed");
    assert_eq!(git_ok(&root, ["rev-parse", "HEAD"]), head);
    assert!(git_ok(&root, ["status", "--porcelain=v1"]).is_empty());
}

#[test]
fn approved_publication_can_select_an_existing_branch() {
    let repository = repository();
    let root = std::fs::canonicalize(repository.path()).unwrap();
    let original = current_branch(repository.path()).unwrap();
    git_ok(repository.path(), ["branch", "release"]);
    let proposal = RepositoryProposal {
        path: ".".into(),
        reset: None,
        files: vec![],
        branch: Some("release".into()),
        commit_message: None,
        sync: SyncMode::None,
        sync_base: None,
        push: PushMode::None,
        pull_request: None,
    };

    publish_repository(&root, &proposal, false).unwrap();

    assert_eq!(current_branch(repository.path()).unwrap(), "release");
    assert_ne!(original, "release");
}

#[test]
fn approved_push_does_not_require_a_pull_request() {
    let repository = repository();
    let remote = tempfile::tempdir().unwrap();
    git_ok(remote.path(), ["init", "--bare"]);
    git_ok(
        repository.path(),
        ["remote", "add", "origin", remote.path().to_str().unwrap()],
    );
    std::fs::write(repository.path().join("app.txt"), "after\n").unwrap();
    let root = std::fs::canonicalize(repository.path()).unwrap();
    let mut proposal = repo_proposal(".", &["app.txt"]);
    proposal.push = PushMode::Normal;

    let result = publish_repository(&root, &proposal, false).unwrap();

    let branch = current_branch(repository.path()).unwrap();
    let remote_commit = git_ok(
        repository.path(),
        ["ls-remote", "origin", &format!("refs/heads/{branch}")],
    );
    assert!(remote_commit.starts_with(result.commit.as_deref().unwrap()));
    assert_eq!(result.push, PushMode::Normal);
    assert!(result.pull_request.is_none());
}

#[test]
fn approved_sync_fast_forwards_hml_without_pushing() {
    let (local, _remote, peer) = linked_hml_repositories();
    let remote_commit = advance_remote(peer.path(), "remote.txt", "remote change\n");
    let root = std::fs::canonicalize(local.path()).unwrap();
    let mut proposal = repo_proposal(".", &[]);
    proposal.commit_message = None;
    proposal.branch = Some("hml".into());
    proposal.sync = SyncMode::FfOnly;

    let result = publish_repository(&root, &proposal, false).unwrap();
    let sync = result.sync.unwrap();

    assert!(matches!(sync.outcome, SyncOutcome::FastForwarded));
    assert_eq!(sync.remote_branch, "origin/hml");
    assert_eq!(git_ok(local.path(), ["rev-parse", "HEAD"]), remote_commit);
    assert_eq!(result.push, PushMode::None);
}

#[test]
fn approved_commit_and_sync_rebase_preserve_local_work_on_new_remote_history() {
    let (local, remote, peer) = linked_hml_repositories();
    let remote_commit = advance_remote(peer.path(), "remote.txt", "remote change\n");
    std::fs::write(local.path().join("app.txt"), "local change\n").unwrap();
    let root = std::fs::canonicalize(local.path()).unwrap();
    let mut proposal = repo_proposal(".", &["app.txt"]);
    proposal.branch = Some("hml".into());
    proposal.sync = SyncMode::Rebase;

    let result = publish_repository(&root, &proposal, false).unwrap();
    let head = git_ok(local.path(), ["rev-parse", "HEAD"]);
    let sync = result.sync.unwrap();

    assert!(matches!(sync.outcome, SyncOutcome::Rebased));
    assert_eq!(result.commit.as_deref(), Some(head.as_str()));
    assert!(is_ancestor(local.path(), &remote_commit, &head).unwrap());
    assert_local_change_survived(local.path());
    assert_eq!(
        git_ok(remote.path(), ["rev-parse", "refs/heads/hml"]),
        remote_commit
    );
}

#[test]
fn fast_forward_sync_refuses_divergence_without_rewriting_local_commits() {
    let (local, _remote, peer) = linked_hml_repositories();
    advance_remote(peer.path(), "remote.txt", "remote change\n");
    std::fs::write(local.path().join("app.txt"), "local change\n").unwrap();
    git_ok(local.path(), ["add", "app.txt"]);
    git_ok(
        local.path(),
        ["commit", "--no-gpg-sign", "-m", "feat: local change"],
    );
    let before = git_ok(local.path(), ["rev-parse", "HEAD"]);
    let root = std::fs::canonicalize(local.path()).unwrap();
    let mut proposal = repo_proposal(".", &[]);
    proposal.commit_message = None;
    proposal.sync = SyncMode::FfOnly;

    let failure = publish_repository(&root, &proposal, false).err().unwrap();

    assert_eq!(failure.code, "publication_sync_diverged");
    assert_eq!(git_ok(local.path(), ["rev-parse", "HEAD"]), before);
    assert_local_change_survived(local.path());
}

#[test]
fn conflicted_rebase_is_aborted_and_preserves_local_commit() {
    let (local, _remote, peer) = linked_hml_repositories();
    advance_remote(peer.path(), "app.txt", "remote change\n");
    std::fs::write(local.path().join("app.txt"), "local change\n").unwrap();
    git_ok(local.path(), ["add", "app.txt"]);
    git_ok(
        local.path(),
        ["commit", "--no-gpg-sign", "-m", "feat: local change"],
    );
    let before = git_ok(local.path(), ["rev-parse", "HEAD"]);
    let root = std::fs::canonicalize(local.path()).unwrap();
    let mut proposal = repo_proposal(".", &[]);
    proposal.commit_message = None;
    proposal.sync = SyncMode::Rebase;

    let failure = publish_repository(&root, &proposal, false).err().unwrap();

    assert_eq!(failure.code, "publication_sync_conflict");
    assert!(failure.message.contains(&before));
    assert_eq!(git_ok(local.path(), ["rev-parse", "HEAD"]), before);
    assert_local_change_survived(local.path());
    assert!(!rebase_in_progress(local.path()).unwrap());
}

#[test]
fn a_sync_failure_after_commit_reports_the_created_commit_for_recovery() {
    let (local, _remote, peer) = linked_hml_repositories();
    advance_remote(peer.path(), "app.txt", "remote change\n");
    std::fs::write(local.path().join("app.txt"), "local change\n").unwrap();
    let root = std::fs::canonicalize(local.path()).unwrap();
    let mut proposal = repo_proposal(".", &["app.txt"]);
    proposal.sync = SyncMode::Rebase;

    let failure = publish_repository(&root, &proposal, false).err().unwrap();
    let created = git_ok(local.path(), ["rev-parse", "HEAD"]);

    assert_eq!(failure.code, "publication_sync_conflict");
    assert!(failure.message.contains(&created));
    assert_local_change_survived(local.path());
    assert!(!rebase_in_progress(local.path()).unwrap());
}

#[test]
fn a_commit_followed_by_sync_conflict_is_reported_as_partial_work() {
    let (local, _remote, peer) = linked_hml_repositories();
    advance_remote(peer.path(), "app.txt", "remote change\n");
    std::fs::write(local.path().join("app.txt"), "local change\n").unwrap();
    let root = std::fs::canonicalize(local.path()).unwrap();
    let before = git_ok(local.path(), ["rev-parse", "HEAD"]);
    let mut repository = repo_proposal(".", &["app.txt"]);
    repository.sync = SyncMode::Rebase;
    let proposal = Proposal {
        summary: "Commit e sincronização da hml".into(),
        authorization: None,
        repositories: vec![repository],
    };

    let result: Value = serde_json::from_str(&apply(&root, &proposal, None)).unwrap();

    assert_eq!(result["status"], "partial");
    assert_eq!(result["error"]["code"], "publication_sync_conflict");
    assert_eq!(result["failedRepository"]["before"]["head"], before);
    assert_eq!(
        result["failedRepository"]["after"]["head"],
        git_ok(local.path(), ["rev-parse", "HEAD"])
    );
}

struct ExistingPullRequestGithub {
    pull_request: PullRequestState,
    published_remote: Option<PathBuf>,
    created: std::cell::Cell<usize>,
    merges: std::cell::RefCell<Vec<(String, String)>>,
}

impl GithubClient for ExistingPullRequestGithub {
    fn authenticated(&self, _directory: &Path) -> Result<(), AgentError> {
        Ok(())
    }

    fn find_open(
        &self,
        directory: &Path,
        _base: &str,
        head: &str,
    ) -> Result<Option<PullRequestState>, AgentError> {
        if let Some(remote) = &self.published_remote {
            assert_eq!(
                git_ok(remote, ["rev-parse", &format!("refs/heads/{head}")]),
                git_ok(directory, ["rev-parse", "HEAD"]),
                "Pull request lookup must follow the confirmed push"
            );
        }
        Ok(Some(self.pull_request.clone()))
    }

    fn create(
        &self,
        _directory: &Path,
        _proposal: &PullRequestProposal,
        _head: &str,
    ) -> Result<PullRequestState, AgentError> {
        self.created.set(self.created.get() + 1);
        Err(AgentError::internal())
    }

    fn merge(
        &self,
        _directory: &Path,
        pull_request: &PullRequestState,
        _proposal: &MergeProposal,
    ) -> Result<(), AgentError> {
        self.merges
            .borrow_mut()
            .push((pull_request.url.clone(), pull_request.head_commit.clone()));
        Ok(())
    }
}

#[test]
fn approved_merge_reuses_an_existing_pull_request_without_creating_a_duplicate() {
    let repository = repository();
    git_ok(
        repository.path(),
        [
            "remote",
            "add",
            "origin",
            "https://example.test/owner/project.git",
        ],
    );
    let root = std::fs::canonicalize(repository.path()).unwrap();
    let head = git_ok(repository.path(), ["rev-parse", "HEAD"]);
    let github = ExistingPullRequestGithub {
        pull_request: PullRequestState {
            url: "https://github.test/owner/project/pull/42".into(),
            head_commit: head.clone(),
        },
        published_remote: None,
        created: std::cell::Cell::new(0),
        merges: std::cell::RefCell::new(vec![]),
    };
    let proposal = RepositoryProposal {
        path: ".".into(),
        reset: None,
        files: vec![],
        branch: None,
        commit_message: None,
        sync: SyncMode::None,
        sync_base: None,
        push: PushMode::None,
        pull_request: Some(PullRequestProposal {
            base: "hml".into(),
            title: "PR existente".into(),
            body: "Reutilizar a PR aberta e concluir o merge aprovado.".into(),
            draft: false,
            merge: Some(MergeProposal {
                method: MergeMethod::Squash,
                delete_branch: true,
            }),
        }),
    };

    let result = publish_repository_with(&root, &proposal, Some(&github)).unwrap();

    assert_eq!(github.created.get(), 0);
    assert_eq!(
        github.merges.borrow().as_slice(),
        &[("https://github.test/owner/project/pull/42".into(), head,)]
    );
    assert_eq!(
        result.pull_request.as_deref(),
        Some("https://github.test/owner/project/pull/42")
    );
    assert!(result.pull_request_reused);
    assert!(result.merged);
}

#[test]
fn proposal_rejects_staged_files_that_are_missing_from_the_drawer() {
    let repository = repository();
    let root = std::fs::canonicalize(repository.path()).unwrap();
    std::fs::write(repository.path().join("app.txt"), "after\n").unwrap();
    std::fs::write(repository.path().join("outside.txt"), "staged\n").unwrap();
    git_ok(repository.path(), ["add", "outside.txt"]);
    let failure = validate_repository(&root, &repo_proposal(".", &["app.txt"]), false).unwrap_err();
    assert_eq!(failure.code, "publication_staged_scope");
}

#[test]
fn proposal_requires_literal_changed_files_instead_of_a_directory_pathspec() {
    let repository = repository();
    let root = std::fs::canonicalize(repository.path()).unwrap();
    std::fs::create_dir(root.join("src")).unwrap();
    std::fs::write(root.join("src/app.txt"), "new\n").unwrap();
    let failure = validate_repository(&root, &repo_proposal(".", &["src"]), false).unwrap_err();
    assert_eq!(failure.code, "invalid_publication_proposal");
    assert!(failure.message.contains("não possui uma alteração Git"));
}
