//! The turn keeps its model/transport, but OAuth tokens must outlive neither expiry nor a 401.
use super::*;
use crate::{openai_codex::OpenAiCodexState, persistence::AppState};
use std::path::PathBuf;

pub(super) struct Authentication {
    state: AppState,
    oauth: OpenAiCodexState,
    home: PathBuf,
    alias: String,
    refreshable: bool,
    current: tokio::sync::Mutex<CodexCredential>,
}

impl Authentication {
    pub(super) fn new(
        state: AppState,
        oauth: OpenAiCodexState,
        home: PathBuf,
        alias: String,
        credential: CodexCredential,
    ) -> Self {
        Self {
            state,
            oauth,
            home,
            alias,
            refreshable: credential.custom.is_none(),
            current: tokio::sync::Mutex::new(credential),
        }
    }

    pub(super) fn can_refresh(&self) -> bool {
        self.refreshable
    }

    pub(super) async fn credential(
        &self,
        force: bool,
        mut signal: watch::Receiver<bool>,
    ) -> Result<CodexCredential, AgentError> {
        if *signal.borrow() {
            return Err(AgentError::cancelled());
        }
        let mut current = tokio::select! {
            _ = cancelled(&mut signal) => return Err(AgentError::cancelled()),
            current = self.current.lock() => current,
        };
        let cached = !self.refreshable || !force && !current.needs_refresh()?;
        let state = self.state.clone();
        let oauth = self.oauth.clone();
        let home = self.home.clone();
        let alias = self.alias.clone();
        let previous = current.clone();
        let refresh = tauri::async_runtime::spawn_blocking(move || {
            if cached {
                verify_binding(&state, &home, &alias, &previous)?;
                Ok(previous)
            } else {
                oauth.renew_inference_credential(&state, &home, &alias, &previous, force)
            }
        });
        *current = tokio::select! {
            _ = cancelled(&mut signal) => return Err(AgentError::cancelled()),
            result = refresh => result.map_err(|_| AgentError::internal())??,
        };
        Ok(current.clone())
    }
}

fn verify_binding(
    state: &AppState,
    home: &std::path::Path,
    alias: &str,
    credential: &CodexCredential,
) -> Result<(), crate::openai_codex::ProviderError> {
    use crate::openai_codex::ProviderError;
    let record = state
        .list_provider_accounts(home)?
        .into_iter()
        .find(|record| record.alias == alias)
        .ok_or_else(|| {
            ProviderError::new("account_missing", "A conta selecionada foi desconectada.")
        })?;
    if !record.enabled {
        return Err(ProviderError::new(
            "account_disabled",
            "Ative a conta nas configurações para usá-la.",
        ));
    }
    if !credential.matches_account(&record) {
        return Err(ProviderError::new(
            "account_mismatch",
            "A conta mudou durante a execução. Envie uma nova mensagem com a conta desejada.",
        ));
    }
    if record.provider_kind == "custom" {
        let current = credential.custom.as_ref().ok_or_else(|| {
            ProviderError::new(
                "account_mismatch",
                "A configuração do provedor mudou durante a execução.",
            )
        })?;
        let configured = crate::openai_codex::custom::load(state, home, alias)?;
        // Keep the credential bound to the destination and authentication used
        // when the turn started. Catalog edits can apply on the next turn.
        if current.endpoint()? != configured.endpoint()?
            || current.auth_mode != configured.auth_mode
        {
            return Err(ProviderError::new(
                "account_mismatch",
                "O endereço ou a autenticação mudou durante a execução. Envie uma nova mensagem para usar a configuração atual.",
            ));
        }
    }
    Ok(())
}

pub(super) fn unauthorized(error: &AgentError) -> bool {
    error.code == "provider_auth"
        && error
            .provider_metadata
            .as_ref()
            .is_some_and(|metadata| metadata.http_status == Some(401) && !metadata.retry_declined)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn custom_key_stops_when_the_account_is_disabled_or_the_endpoint_changes() {
        let home = tempfile::tempdir().unwrap();
        let state = AppState::default();
        let alias = "local-test";
        let mut config: crate::openai_codex::custom::Config = serde_json::from_value(json!({
            "baseUrl":"http://localhost:1234/v1","protocol":"openai-completions","authMode":"bearer","tokenField":"max_tokens",
            "models":[{"id":"test","name":"Test","contextWindow":6000,"maxOutputTokens":1024,
                "supportsImages":false,"supportsTools":true,"reasoning":"none","reasoningLevels":[],
                "defaultReasoningLevel":null,"thinkingBudget":null}]
        })).unwrap();
        state.with_connection(home.path(), |db| {
            db.execute("INSERT INTO provider_accounts(alias,provider_kind,account_id) VALUES (?1,'custom','custom:test')", [alias])?;
            db.execute("INSERT INTO custom_provider_configs(alias,config) VALUES (?1,?2)", rusqlite::params![alias, serde_json::to_string(&config).unwrap()])?;
            Ok::<_, crate::persistence::PersistenceError>(())
        }).unwrap();
        let mut credential =
            CodexCredential::new("synthetic-key", "", i64::MAX, "custom:test", None, None);
        credential.custom = Some(config.clone());
        let authentication = Authentication::new(
            state.clone(),
            OpenAiCodexState::default(),
            home.path().to_path_buf(),
            alias.into(),
            credential,
        );
        let (_stop, signal) = watch::channel(false);
        assert!(!authentication.can_refresh());
        assert!(authentication
            .credential(false, signal.clone())
            .await
            .is_ok());
        state
            .with_connection(home.path(), |db| {
                db.execute(
                    "UPDATE provider_accounts SET enabled=0 WHERE alias=?1",
                    [alias],
                )?;
                Ok::<_, crate::persistence::PersistenceError>(())
            })
            .unwrap();
        let error = authentication
            .credential(false, signal.clone())
            .await
            .err()
            .unwrap();
        assert_eq!(error.code, "account_disabled");
        config.base_url = "http://localhost:2345/v1".into();
        state
            .with_connection(home.path(), |db| {
                db.execute(
                    "UPDATE provider_accounts SET enabled=1 WHERE alias=?1",
                    [alias],
                )?;
                db.execute(
                    "UPDATE custom_provider_configs SET config=?2 WHERE alias=?1",
                    rusqlite::params![alias, serde_json::to_string(&config).unwrap()],
                )?;
                Ok::<_, crate::persistence::PersistenceError>(())
            })
            .unwrap();
        let error = authentication
            .credential(false, signal)
            .await
            .err()
            .unwrap();
        assert_eq!(error.code, "account_mismatch");
        state.close();
    }

    #[tokio::test]
    async fn cached_tokens_stop_when_the_bound_account_is_removed_disabled_or_replaced() {
        for (change, expected) in [
            ("removed", "account_missing"),
            ("disabled", "account_disabled"),
            ("replaced", "account_mismatch"),
        ] {
            let home = tempfile::tempdir().unwrap();
            let state = AppState::default();
            let alias = "openai-codex-test";
            state
                .with_connection(home.path(), |db| {
                    crate::persistence::insert_provider_account(db, alias, "original", None)?;
                    Ok::<_, crate::persistence::PersistenceError>(())
                })
                .unwrap();
            let authentication = Authentication::new(
                state.clone(),
                OpenAiCodexState::default(),
                home.path().to_path_buf(),
                alias.into(),
                CodexCredential::new(
                    "synthetic-access",
                    "synthetic-refresh",
                    i64::MAX,
                    "original",
                    None,
                    None,
                ),
            );
            let (_stop, signal) = watch::channel(false);
            assert!(authentication
                .credential(false, signal.clone())
                .await
                .is_ok());
            state.with_connection(home.path(), |db| {
                match change {
                    "removed" => crate::persistence::delete_provider_account(db, alias)?,
                    "disabled" => { db.execute("UPDATE provider_accounts SET enabled=0 WHERE alias=?1", [alias])?; }
                    "replaced" => { db.execute("UPDATE provider_accounts SET account_id='replacement' WHERE alias=?1", [alias])?; }
                    _ => unreachable!(),
                }
                Ok::<_, crate::persistence::PersistenceError>(())
            }).unwrap();
            let result = authentication.credential(false, signal).await;
            assert_eq!(
                result
                    .err()
                    .expect("cached identity must be revalidated")
                    .code,
                expected
            );
            state.close();
        }
    }
}
