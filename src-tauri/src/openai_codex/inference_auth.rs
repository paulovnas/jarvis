//! Renew a running inference without rediscovering models or switching accounts.
use super::*;

impl CodexCredential {
    pub(crate) fn needs_refresh(&self) -> Result<bool, ProviderError> {
        Ok(self.custom.is_none() && self.expires <= current_time_millis()?.saturating_add(60_000))
    }

    pub(crate) fn matches_account(&self, record: &ProviderAccountRecord) -> bool {
        // An older credential may still deserialize while Keychain cleanup is pending.
        if self.project_id.is_some() {
            return false;
        }
        let kind = if self.is_xai() {
            xai::KIND
        } else if self.account_id.starts_with("opencode-go:") {
            "opencode-go"
        } else if self.custom.is_some() {
            "custom"
        } else {
            "openai-codex"
        };
        record.provider_kind == kind && record.account_id == self.account_id
    }
}

impl OpenAiCodexState {
    #[cfg(test)]
    pub(crate) fn with_test_refresh_endpoint(
        alias: &str,
        credential: &CodexCredential,
        token_url: String,
    ) -> Self {
        let store = std::sync::Arc::new(InMemorySecretStore::default());
        store.store(alias, credential).unwrap();
        Self {
            manager: std::sync::Arc::new(OAuthManager::new(
                OAuthEndpoints::test(OPENAI_CODEX_AUTHORIZE_URL, token_url),
                Vec::new(),
                std::time::Duration::from_secs(5),
                store,
            )),
        }
    }

    pub(crate) fn renew_inference_credential(
        &self,
        state: &persistence::AppState,
        home: &std::path::Path,
        alias: &str,
        current: &CodexCredential,
        force: bool,
    ) -> Result<CodexCredential, ProviderError> {
        if current.custom.is_some() {
            return Ok(current.clone());
        }
        let _guard = self
            .manager
            .credentials_guard
            .lock()
            .map_err(|_| ProviderError::internal())?;
        let records = state
            .list_provider_accounts(home)
            .map_err(|_| ProviderError::database())?;
        let record = records
            .iter()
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
        let mut stored = self.manager.secret_store.load(alias).map_err(|_| {
            ProviderError::new(
                "credential_missing",
                "Reconecte a conta nas configurações para enviar mensagens.",
            )
        })?;
        if !current.matches_account(record)
            || !stored.matches_account(record)
            || stored.project_id != current.project_id
        {
            return Err(ProviderError::new(
                "account_mismatch",
                "A conta mudou durante a execução. Envie uma nova mensagem com a conta desejada.",
            ));
        }
        // A quota probe or another worker may already have rotated this token.
        if stored.needs_refresh()? || (force && stored.access == current.access) {
            stored = refresh_credential(&self.manager.endpoints, &stored)?;
            if !stored.matches_account(record) || stored.project_id != current.project_id {
                return Err(ProviderError::new("account_mismatch", "A renovação retornou outra conta. Reconecte a conta desejada nas configurações."));
            }
            self.manager
                .secret_store
                .store(alias, &stored)
                .map_err(|_| ProviderError::internal())?;
        }
        // Keep the selected model's metadata and endpoint fixed for this turn.
        let mut renewed = current.clone();
        renewed.access = stored.access;
        renewed.refresh = stored.refresh;
        renewed.expires = stored.expires;
        Ok(renewed)
    }
}
