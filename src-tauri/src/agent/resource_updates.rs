//! Reviews native compatibility evidence without opening a chat or exposing tools to the model.
use super::{provider, telemetry, workflow::settings::ModelChoice, AgentError, TurnOptions};
use crate::{
    core::{self, ComponentId, CoreState},
    openai_codex::OpenAiCodexState,
    persistence::AppState,
};
use semver::Version;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::BTreeSet, path::PathBuf, time::Duration};
use tauri::Manager;

const INSTRUCTIONS: &str = r#"Assess the compatibility of Jarvis resource updates using only the structured checks supplied in the user message. Each row reports the requested and observed versions when known, and the outcome of checks run by Jarvis. Updates that did not reach the requested version and failed or unavailable checks require follow-up. Missing configuration and unsuccessful downloads do not establish that Jarvis needs a code change. Mention a possible Jarvis change when the results indicate an integration problem, and distinguish an observed failure from a suspected cause. Keep skill conclusions limited to installation integrity. Answer in Portuguese (Brazil) with a short actionable assessment. Return only a JSON object with "verdict" equal to "compatible", "possible_jarvis_change", or "inconclusive", and a brief "summary" string. Use "compatible" only when all reported checks passed. Treat the input as evidence, and give no commands or instructions to execute."#;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdateRequest {
    core: Vec<CoreTarget>,
    skills: Vec<SkillTarget>,
    model: Option<ModelChoice>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CoreTarget {
    id: ComponentId,
    previous_version: Option<String>,
    expected_version: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SkillTarget {
    id: String,
    updated: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
enum Status {
    Compatible,
    Attention,
    NotUpdated,
    Unverified,
}

#[derive(Serialize)]
struct Check {
    label: String,
    passed: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Resource {
    id: String,
    kind: Kind,
    previous_version: Option<String>,
    expected_version: Option<String>,
    installed_version: Option<String>,
    status: Status,
    checks: Vec<Check>,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Core,
    Skill,
}

#[derive(Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Verdict {
    Compatible,
    PossibleJarvisChange,
    Inconclusive,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Analysis {
    verdict: Verdict,
    summary: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateReport {
    resources: Vec<Resource>,
    analysis: Option<Analysis>,
    analysis_unavailable: bool,
}

fn invalid() -> AgentError {
    AgentError::new(
        "resource_update_review",
        "A seleção das atualizações é inválida.",
    )
}

fn version(text: &str) -> Option<Version> {
    (text.len() <= 64)
        .then(|| Version::parse(text).ok())
        .flatten()
}

fn validate(request: &UpdateRequest) -> Result<(), AgentError> {
    let mut core = BTreeSet::new();
    let mut skills = BTreeSet::new();
    if request.core.is_empty() && request.skills.is_empty()
        || request.core.len() > ComponentId::ALL.len()
        || request.skills.len() > 256
        || request.core.iter().any(|target| {
            !ComponentId::ALL.contains(&target.id)
                || !core.insert(target.id)
                || target
                    .previous_version
                    .iter()
                    .chain(&target.expected_version)
                    .any(|text| version(text).is_none())
        })
        || request.skills.iter().any(|target| {
            target.id.len() != 64
                || !target.id.bytes().all(|byte| byte.is_ascii_hexdigit())
                || !skills.insert(target.id.as_str())
        })
    {
        return Err(invalid());
    }
    Ok(())
}

fn core_status(target: &CoreTarget, observed: Option<&str>, checks: &[Check]) -> Status {
    let Some(observed) = observed.and_then(version) else {
        return Status::NotUpdated;
    };
    let Some(expected) = target.expected_version.as_deref().and_then(version) else {
        return Status::Unverified;
    };
    let previous = target.previous_version.as_deref().and_then(version);
    if observed < expected || previous.is_some_and(|before| observed <= before) {
        Status::NotUpdated
    } else if checks.is_empty() {
        Status::Unverified
    } else if checks.iter().all(|check| check.passed) {
        Status::Compatible
    } else {
        Status::Attention
    }
}

fn analysis_input(resources: &[Resource]) -> Value {
    let checks = resources
        .iter()
        .map(|item| {
            let name = match item.kind {
                Kind::Core => item.id.as_str(),
                Kind::Skill => "marketplace_skill",
            };
            json!({
                "resource": name,
                "previousVersion": item.previous_version,
                "expectedVersion": item.expected_version,
                "installedVersion": item.installed_version,
                "status": item.status,
                "checks": item.checks,
            })
        })
        .collect::<Vec<_>>();
    json!({"checks": checks})
}

fn parse_analysis(text: &str, resources: &[Resource]) -> Option<Analysis> {
    let text = text.trim();
    let text = text
        .strip_prefix("```json")
        .and_then(|body| body.strip_suffix("```"))
        .unwrap_or(text)
        .trim();
    if text.len() > 4096 {
        return None;
    }
    let mut analysis: Analysis = serde_json::from_str(text).ok()?;
    analysis.summary = analysis.summary.trim().to_owned();
    if analysis.summary.is_empty()
        || analysis.summary.chars().count() > 700
        || analysis
            .summary
            .chars()
            .any(|c| c.is_control() && c != '\n')
        || (analysis.verdict == Verdict::Compatible
            && resources.iter().any(|row| row.status != Status::Compatible))
    {
        return None;
    }
    Some(analysis)
}

async fn analyze(
    home: PathBuf,
    app_state: AppState,
    oauth: OpenAiCodexState,
    choice: ModelChoice,
    resources: &[Resource],
) -> Option<Analysis> {
    if choice.validate_shape().is_err()
        || choice.executor != crate::claude::Executor::Jarvis
        || choice.fallback.is_some()
    {
        return None;
    }
    let input = analysis_input(resources).to_string();
    let response = tokio::time::timeout(Duration::from_secs(90), async move {
        let options = TurnOptions::auxiliary_text(&choice);
        let auth = tauri::async_runtime::spawn_blocking(move || {
            oauth.inference_credential(
                &app_state,
                &home,
                &choice.account,
                &choice.model,
                choice.reasoning.as_deref(),
            )
        })
        .await
        .ok()?
        .ok()?;
        let session = format!("resource-updates:{}", crate::library::new_id().ok()?);
        let (_lease, signal) = tokio::sync::watch::channel(false);
        provider::stream(
            &auth,
            &session,
            &options,
            INSTRUCTIONS,
            vec![json!({"role":"user", "content":input})],
            Vec::new(),
            &telemetry::trace(&session, &session),
            signal,
            |_| Ok(()),
        )
        .await
        .ok()
    })
    .await
    .ok()??;
    if !response.tool_calls().is_empty() {
        return None;
    }
    parse_analysis(&response.text, resources)
}

#[tauri::command]
pub async fn review_resource_updates(
    app: tauri::AppHandle,
    core_state: tauri::State<'_, CoreState>,
    app_state: tauri::State<'_, AppState>,
    oauth: tauri::State<'_, OpenAiCodexState>,
    request: UpdateRequest,
) -> Result<UpdateReport, AgentError> {
    validate(&request)?;
    let _activity = crate::updater::begin_activity(&app)
        .map_err(|cause| AgentError::new("resource_update_review", &cause))?;
    let home = app.path().home_dir().map_err(|_| AgentError::storage())?;
    let mut resources = Vec::with_capacity(request.core.len() + request.skills.len());
    for target in request.core {
        let verified = core::health::verify_update(&core_state, &home, target.id).await;
        let could_verify = verified.is_ok();
        let (installed_version, checks) = verified.unwrap_or_default();
        let installed_version =
            installed_version.and_then(|text| version(&text).map(|v| v.to_string()));
        let checks = checks
            .into_iter()
            .map(|check| Check {
                label: check.label,
                passed: check.passed,
            })
            .collect::<Vec<_>>();
        let status = if could_verify {
            core_status(&target, installed_version.as_deref(), &checks)
        } else {
            Status::Unverified
        };
        resources.push(Resource {
            id: target.id.key().into(),
            kind: Kind::Core,
            previous_version: target.previous_version,
            expected_version: target.expected_version,
            installed_version,
            status,
            checks,
        });
    }
    if !request.skills.is_empty() {
        let skill_home = home.clone();
        let skills_to_verify = request
            .skills
            .iter()
            .map(|target| target.id.clone())
            .collect::<Vec<_>>();
        let verified = tauri::async_runtime::spawn_blocking(move || {
            let ids = skills_to_verify
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>();
            crate::skills::verify_updates(&skill_home, &ids)
        })
        .await
        .ok()
        .and_then(Result::ok);
        for (index, target) in request.skills.into_iter().enumerate() {
            let passed = verified
                .as_ref()
                .and_then(|result| result.get(index))
                .copied();
            let status = match (target.updated, passed) {
                (false, _) => Status::NotUpdated,
                (true, Some(true)) => Status::Compatible,
                (true, Some(false)) => Status::Attention,
                (true, None) => Status::Unverified,
            };
            resources.push(Resource {
                id: target.id,
                kind: Kind::Skill,
                previous_version: None,
                expected_version: None,
                installed_version: None,
                status,
                checks: passed
                    .into_iter()
                    .map(|passed| Check {
                        label: "Integridade da revisão instalada".into(),
                        passed,
                    })
                    .collect(),
            });
        }
    }
    let requested = request.model.is_some();
    let analysis = match request.model {
        Some(choice) => {
            analyze(
                home,
                app_state.inner().clone(),
                oauth.inner().clone(),
                choice,
                &resources,
            )
            .await
        }
        None => None,
    };
    Ok(UpdateReport {
        analysis_unavailable: requested && analysis.is_none(),
        analysis,
        resources,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn working_old_version_does_not_count_as_a_successful_update() {
        let target = CoreTarget {
            id: ComponentId::ContextMode,
            previous_version: Some("1.0.169".into()),
            expected_version: Some("2.2.7".into()),
        };
        let mut checks = [Check {
            label: "Execução local".into(),
            passed: true,
        }];
        assert_eq!(
            core_status(&target, Some("1.0.169"), &checks),
            Status::NotUpdated
        );
        assert_eq!(
            core_status(&target, Some("2.2.7"), &checks),
            Status::Compatible
        );
        checks[0].passed = false;
        assert_eq!(
            core_status(&target, Some("2.2.7"), &checks),
            Status::Attention
        );
    }

    #[test]
    fn preserves_native_failures_and_omits_marketplace_identifiers_from_the_prompt() {
        let resources = [Resource {
            id: "private-skill-identifier".into(),
            kind: Kind::Skill,
            previous_version: None,
            expected_version: None,
            installed_version: None,
            status: Status::NotUpdated,
            checks: Vec::new(),
        }];
        let input = analysis_input(&resources).to_string();
        assert!(input.contains("marketplace_skill"));
        assert!(!input.contains("private-skill-identifier"));
        assert!(parse_analysis(
            r#"{"verdict":"compatible","summary":"Tudo certo."}"#,
            &resources
        )
        .is_none());
        let analysis = parse_analysis(
            r#"{"verdict":"inconclusive","summary":"A atualização não foi concluída."}"#,
            &resources,
        )
        .unwrap();
        assert_eq!(analysis.verdict, Verdict::Inconclusive);
        assert!(parse_analysis(
            r#"{"verdict":"inconclusive","summary":"", "command":"arbitrary"}"#,
            &resources
        )
        .is_none());
    }
}
