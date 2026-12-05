use super::{
    error, github_success, runner, AgentError, CliGithub, GithubClient, MergeProposal,
    PullRequestState,
};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::{
    collections::HashSet,
    path::Path,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Status {
    #[default]
    NotRequested,
    NotObserved,
    Pending,
    Passed,
    Skipped,
    Failed,
    Unavailable,
}

#[derive(Debug, Default, Serialize)]
struct Stage {
    status: Status,
    items: Vec<Signal>,
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
}

impl Stage {
    fn record(&mut self, observed: Result<Vec<Signal>, AgentError>) {
        match observed {
            Ok(items) => {
                self.status = if items.iter().any(|item| outcome(item) == Status::Failed) {
                    Status::Failed
                } else if items.iter().any(|item| outcome(item) == Status::Pending) {
                    Status::Pending
                } else if items.is_empty() {
                    Status::NotObserved
                } else if items.iter().all(|item| outcome(item) == Status::Skipped) {
                    Status::Skipped
                } else {
                    Status::Passed
                };
                self.items = items;
                self.detail = None;
            }
            Err(cause) => {
                self.status = Status::Unavailable;
                self.detail = Some(cause.message);
            }
        }
    }

    fn set(&mut self, status: Status, detail: impl Into<String>) {
        self.status = status;
        self.detail = Some(detail.into());
    }
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Report {
    checks: Stage,
    merge: Stage,
    pub(super) merge_commit: Option<String>,
    actions: Stage,
    deployments: Stage,
}

impl Report {
    pub(super) fn merged(&self) -> bool {
        self.merge.status == Status::Passed
    }

    pub(super) fn incomplete(&self) -> bool {
        [&self.checks, &self.merge, &self.actions, &self.deployments]
            .into_iter()
            .any(|stage| {
                matches!(
                    stage.status,
                    Status::Failed | Status::Pending | Status::Unavailable
                )
            })
    }

    pub(super) fn unavailable(cause: AgentError) -> Self {
        let mut report = Self::default();
        report.checks.set(Status::Unavailable, cause.message);
        report
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Signal {
    name: String,
    #[serde(default)]
    status: String,
    conclusion: Option<String>,
    url: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CheckContext {
    name: Option<String>,
    context: Option<String>,
    status: Option<String>,
    state: Option<String>,
    conclusion: Option<String>,
    details_url: Option<String>,
    target_url: Option<String>,
}

impl From<CheckContext> for Signal {
    fn from(check: CheckContext) -> Self {
        // gh includes empty strings for fields from the other GraphQL variant.
        let nonempty = |value: Option<String>| value.filter(|text| !text.is_empty());
        Self {
            name: nonempty(check.name).or(check.context).unwrap_or_default(),
            status: nonempty(check.status).or(check.state).unwrap_or_default(),
            conclusion: nonempty(check.conclusion),
            url: nonempty(check.details_url).or(nonempty(check.target_url)),
        }
    }
}

fn outcome(item: &Signal) -> Status {
    let state = item.status.to_ascii_lowercase();
    let state = if state == "completed" {
        item.conclusion
            .as_deref()
            .unwrap_or_default()
            .to_ascii_lowercase()
    } else {
        state
    };
    match state.as_str() {
        "success" => Status::Passed,
        "neutral" | "skipped" => Status::Skipped,
        "failure" | "error" | "cancelled" | "timed_out" | "action_required" | "stale"
        | "startup_failure" | "inactive" => Status::Failed,
        _ => Status::Pending,
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct PrState {
    head_ref_oid: String,
    base_ref_name: String,
    state: String,
    merge_commit: Option<Commit>,
    status_check_rollup: Option<Vec<CheckContext>>,
}

#[derive(Deserialize)]
struct Commit {
    oid: String,
}

pub(super) trait Remote {
    fn pull_request(&self, directory: &Path, url: &str) -> Result<PrState, AgentError>;
    fn actions(
        &self,
        directory: &Path,
        url: &str,
        branch: &str,
        sha: &str,
    ) -> Result<Vec<Signal>, AgentError>;
    fn deployments(
        &self,
        directory: &Path,
        url: &str,
        sha: &str,
    ) -> Result<Vec<Signal>, AgentError>;
}

#[derive(Clone, Copy)]
pub(super) struct Watch {
    interval: Duration,
    discovery: Duration,
    limit: Duration,
}

impl Default for Watch {
    fn default() -> Self {
        Self {
            interval: Duration::from_secs(8),
            discovery: Duration::from_secs(32),
            limit: Duration::from_secs(30 * 60),
        }
    }
}

impl Watch {
    #[cfg(test)]
    pub(super) fn for_test(limit: Duration) -> Self {
        Self {
            interval: Duration::ZERO,
            discovery: Duration::ZERO,
            limit,
        }
    }

    fn wait(self, started: Instant) -> Result<bool, AgentError> {
        let remaining = self.limit.saturating_sub(started.elapsed());
        if remaining.is_zero() {
            return Ok(false);
        }
        runner::pause(self.interval.min(remaining))?;
        Ok(true)
    }
}

fn checked_snapshot(
    remote: &dyn Remote,
    directory: &Path,
    pr: &PullRequestState,
    base: &str,
) -> Result<PrState, AgentError> {
    let observed = remote.pull_request(directory, &pr.url)?;
    if !observed.head_ref_oid.eq_ignore_ascii_case(&pr.head_commit)
        || observed.base_ref_name != base
    {
        return Err(error(
            "publication_pull_request_changed",
            "O commit ou a base da pull request mudou. Confira o estado atual antes de prosseguir.",
        ));
    }
    Ok(observed)
}

pub(super) fn follow(
    github: &dyn GithubClient,
    remote: &dyn Remote,
    directory: &Path,
    pr: &PullRequestState,
    base: &str,
    merge: Option<&MergeProposal>,
    watch: Watch,
) -> Report {
    let mut report = Report::default();
    if let Err(cause) = follow_inner(
        github,
        remote,
        directory,
        pr,
        base,
        merge,
        &mut report,
        watch,
    ) {
        let stage = if report.merge.status != Status::NotRequested {
            &mut report.merge
        } else {
            &mut report.checks
        };
        stage.set(Status::Unavailable, cause.message);
    }
    report
}

#[allow(clippy::too_many_arguments)]
fn follow_inner(
    github: &dyn GithubClient,
    remote: &dyn Remote,
    directory: &Path,
    pr: &PullRequestState,
    base: &str,
    merge: Option<&MergeProposal>,
    report: &mut Report,
    watch: Watch,
) -> Result<(), AgentError> {
    let started = Instant::now();
    let mut observed = loop {
        let mut observed = checked_snapshot(remote, directory, pr, base)?;
        let checks = observed.status_check_rollup.take().unwrap_or_default();
        report
            .checks
            .record(Ok(checks.into_iter().map(Signal::from).collect()));
        let discovering =
            report.checks.status == Status::NotObserved && started.elapsed() < watch.discovery;
        if observed.state != "OPEN"
            || (!discovering && report.checks.status != Status::Pending)
            || !watch.wait(started)?
        {
            break observed;
        }
    };
    if observed.state == "OPEN" {
        let Some(merge) = merge else {
            return Ok(());
        };
        if matches!(report.checks.status, Status::Pending | Status::Failed) {
            report.merge.set(
                report.checks.status,
                "Merge aguardando a conclusão dos checks da pull request com sucesso.",
            );
            return Ok(());
        }
        report.merge.status = Status::Pending;
        let merge_result = github.merge(directory, pr, merge);
        let started = Instant::now();
        loop {
            observed = checked_snapshot(remote, directory, pr, base)?;
            if observed.state != "OPEN" {
                break;
            }
            if let Err(cause) = merge_result {
                report.merge.set(Status::Failed, cause.message);
                return Ok(());
            }
            if !watch.wait(started)? {
                report.merge.set(
                    Status::Pending,
                    "O GitHub ainda informa que a pull request está aberta.",
                );
                return Ok(());
            }
        }
    }
    if observed.state != "MERGED" {
        report.merge.set(
            Status::Failed,
            format!("Estado da pull request no GitHub: {}.", observed.state),
        );
        return Ok(());
    }
    report.merge.status = Status::Passed;
    let Some(commit) = observed
        .merge_commit
        .filter(|commit| super::is_commit_id(&commit.oid))
    else {
        report.actions.set(
            Status::Unavailable,
            "O GitHub confirmou o merge, mas não informou o SHA resultante.",
        );
        return Ok(());
    };
    report.merge_commit = Some(commit.oid.clone());
    follow_after_merge(remote, directory, &pr.url, base, &commit.oid, report, watch);
    Ok(())
}

fn follow_after_merge(
    remote: &dyn Remote,
    directory: &Path,
    url: &str,
    base: &str,
    sha: &str,
    report: &mut Report,
    watch: Watch,
) {
    let started = Instant::now();
    let mut quiet_since = None::<Instant>;
    loop {
        report
            .actions
            .record(remote.actions(directory, url, base, sha));
        report
            .deployments
            .record(remote.deployments(directory, url, sha));
        let active = report.actions.status == Status::Pending
            || report.deployments.status == Status::Pending;
        let missing = report.actions.status == Status::NotObserved
            || report.deployments.status == Status::NotObserved;
        if active {
            quiet_since = None;
        } else if !missing
            || quiet_since.get_or_insert_with(Instant::now).elapsed() >= watch.discovery
        {
            break;
        }
        match watch.wait(started) {
            Ok(true) => {}
            Ok(false) => break,
            Err(cause) => {
                for stage in [&mut report.actions, &mut report.deployments] {
                    if matches!(stage.status, Status::Pending | Status::NotObserved) {
                        stage.detail = Some(cause.message.clone());
                    }
                }
                break;
            }
        }
    }
}

fn read<T: DeserializeOwned>(directory: &Path, args: &[&str]) -> Result<T, AgentError> {
    let code = "github_delivery_observation";
    let response = github_success(
        directory,
        args.iter().copied(),
        code,
        "Não foi possível consultar o estado da entrega no GitHub.",
    )?;
    serde_json::from_str(&response)
        .map_err(|_| error(code, "O GitHub devolveu um estado de entrega inválido."))
}

fn repository(url: &str) -> Result<(String, String), AgentError> {
    let invalid = || {
        error(
            "github_delivery_observation",
            "A URL da pull request não identifica um repositório GitHub.",
        )
    };
    let url = url::Url::parse(url).map_err(|_| invalid())?;
    let host = url
        .host_str()
        .filter(|_| url.scheme() == "https")
        .ok_or_else(invalid)?;
    let mut parts = url.path_segments().ok_or_else(invalid)?;
    let (Some(owner), Some(repo), Some("pull"), Some(_)) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(invalid());
    };
    if [owner, repo].iter().any(|name| {
        !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte))
            || name.is_empty()
    }) {
        return Err(invalid());
    }
    Ok((host.to_owned(), format!("{owner}/{repo}")))
}

#[derive(Deserialize)]
struct Deployment {
    id: u64,
    environment: String,
}

#[derive(Deserialize)]
struct DeploymentStatus {
    state: String,
    environment_url: Option<String>,
    log_url: Option<String>,
}

impl Remote for CliGithub {
    fn pull_request(&self, directory: &Path, url: &str) -> Result<PrState, AgentError> {
        read(
            directory,
            &[
                "pr",
                "view",
                url,
                "--json",
                "headRefOid,baseRefName,state,mergeCommit,statusCheckRollup",
            ],
        )
    }

    fn actions(
        &self,
        directory: &Path,
        url: &str,
        branch: &str,
        sha: &str,
    ) -> Result<Vec<Signal>, AgentError> {
        let (host, repo) = repository(url)?;
        read(
            directory,
            &[
                "run",
                "list",
                "--repo",
                &format!("{host}/{repo}"),
                "--branch",
                branch,
                "--commit",
                sha,
                "--limit",
                "100",
                "--json",
                "name,status,conclusion,url",
            ],
        )
    }

    fn deployments(
        &self,
        directory: &Path,
        url: &str,
        sha: &str,
    ) -> Result<Vec<Signal>, AgentError> {
        let (host, repo) = repository(url)?;
        let deployments: Vec<Deployment> = read(
            directory,
            &[
                "api",
                "--hostname",
                &host,
                &format!("repos/{repo}/deployments?sha={sha}&per_page=100"),
            ],
        )?;
        let mut environments = HashSet::new();
        let mut deployments = deployments;
        deployments.sort_unstable_by_key(|deployment| std::cmp::Reverse(deployment.id));
        let mut items = Vec::new();
        for deployment in deployments
            .into_iter()
            .filter(|item| environments.insert(item.environment.clone()))
        {
            let status: Vec<DeploymentStatus> = read(
                directory,
                &[
                    "api",
                    "--hostname",
                    &host,
                    &format!(
                        "repos/{repo}/deployments/{}/statuses?per_page=1",
                        deployment.id
                    ),
                ],
            )?;
            let (state, url) =
                status
                    .into_iter()
                    .next()
                    .map_or(("pending".to_owned(), None), |item| {
                        (
                            item.state,
                            item.environment_url
                                .filter(|value| !value.is_empty())
                                .or(item.log_url),
                        )
                    });
            items.push(Signal {
                name: deployment.environment,
                status: state,
                conclusion: None,
                url,
            });
        }
        Ok(items)
    }
}
