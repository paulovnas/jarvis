use serde::{Deserialize, Serialize};

use crate::persistence::{self, PersistenceError, ProviderAccountRecord};

mod catalog_cache;
pub(crate) mod custom;
pub(crate) mod display_name;
mod inference_auth;
#[cfg(target_os = "macos")]
mod macos_keychain;
pub(crate) mod opencode_go;
mod reauthorization;
pub(crate) mod usage;
pub(crate) mod xai;

pub(crate) const OPENAI_CODEX_ALIAS_PREFIX: &str = "openai-codex-";
pub(crate) const XAI_OAUTH_ALIAS_PREFIX: &str = "xai-oauth-";
#[cfg(target_os = "macos")]
const KEYCHAIN_SERVICE: &str = "com.foxtag.jarvis.openai-codex";
#[cfg(target_os = "macos")]
const DEVELOPMENT_KEYCHAIN_SERVICE: &str = "com.foxtag.jarvis.dev.openai-codex";
#[cfg(target_os = "macos")]
const XAI_KEYCHAIN_SERVICE: &str = "com.foxtag.jarvis.xai-oauth";
#[cfg(target_os = "macos")]
const DEVELOPMENT_XAI_KEYCHAIN_SERVICE: &str = "com.foxtag.jarvis.dev.xai-oauth";
#[cfg(target_os = "macos")]
const ANTIGRAVITY_KEYCHAIN_SERVICE: &str = "com.foxtag.jarvis.antigravity";
#[cfg(target_os = "macos")]
const DEVELOPMENT_ANTIGRAVITY_KEYCHAIN_SERVICE: &str = "com.foxtag.jarvis.dev.antigravity";
pub(crate) const OPENAI_CODEX_BASE_URL: &str = "https://chatgpt.com/backend-api";
// The Codex catalog gates new models by client_version. Use this client's
// release version so model discovery does not stay pinned to an old Codex CLI.
pub(crate) const OPENAI_CODEX_CLIENT_VERSION: &str = env!("CARGO_PKG_VERSION");
const OPENAI_CODEX_PROFILE_CLAIM: &str = "https://api.openai.com/profile";

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub(crate) struct ProviderModel {
    #[serde(default, rename = "supportsFast")]
    pub(crate) supports_fast: bool,
    pub(crate) id: String,
    pub(crate) name: String,
    #[serde(rename = "reasoningLevels")]
    pub(crate) reasoning_levels: Vec<String>,
    #[serde(rename = "defaultReasoningLevel")]
    pub(crate) default_reasoning_level: Option<String>,
    #[serde(
        default,
        rename = "multiAgentReasoningEffort",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) multi_agent_reasoning_effort: Option<String>,
    #[serde(default, rename = "contextWindow")]
    pub(crate) context_window: Option<u64>,
}

/// Fast is an explicit per-chat choice, never inferred from a model slug or plan.
/// Validate against this account's catalog before selecting any transport.
pub(crate) fn validate_service_tier(
    credential: &CodexCredential,
    model: &ProviderModel,
    tier: Option<crate::agent::workflow::settings::ServiceTier>,
) -> Result<(), ProviderError> {
    validate_catalog_service_tier(
        credential.custom.is_none() && credential.project_id.is_none() && !credential.is_xai(),
        model,
        tier,
    )
}

fn validate_catalog_service_tier(
    is_openai_codex: bool,
    model: &ProviderModel,
    tier: Option<crate::agent::workflow::settings::ServiceTier>,
) -> Result<(), ProviderError> {
    if tier.is_none() {
        return Ok(());
    }
    if !is_openai_codex || !model.supports_fast {
        return Err(ProviderError::new(
            "invalid_service_tier",
            "O modo Fast não está disponível para este modelo nesta conta. Selecione Normal ou outro modelo ChatGPT compatível. Atualize os modelos do provedor se necessário.",
        ));
    }
    Ok(())
}

fn selected_model<'a>(
    models: &'a [ProviderModel],
    model: &str,
    reasoning: Option<&str>,
) -> Result<&'a ProviderModel, ProviderError> {
    let selected = models.iter().find(|item| item.id == model).ok_or_else(|| {
        ProviderError::new(
            "invalid_model",
            "O modelo selecionado não está disponível nesta conta.",
        )
    })?;
    if reasoning.is_some_and(|effort| {
        !selected
            .reasoning_levels
            .iter()
            .any(|level| level == effort)
    }) {
        return Err(ProviderError::new(
            "invalid_reasoning",
            "O nível de raciocínio não é aceito pelo modelo selecionado.",
        ));
    }
    Ok(selected)
}

impl ProviderModel {
    /// Ultra is a client mode, not an inference effort. Honor the model's
    /// declared override, then prefer Max or its last ordinary catalog preset.
    pub(crate) fn codex_ultra_effort(&self) -> &str {
        if let Some(effort) = self.multi_agent_reasoning_effort.as_deref() {
            if effort != "ultra" && self.reasoning_levels.iter().any(|level| level == effort) {
                return effort;
            }
        }
        if self.reasoning_levels.iter().any(|level| level == "max") {
            return "max";
        }
        self.reasoning_levels
            .iter()
            .rev()
            .find(|level| level.as_str() != "ultra")
            .map_or("medium", String::as_str)
    }
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ProviderAccountType {
    Personal,
    Enterprise,
    Unknown,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub(crate) enum UsageAlertWindow {
    FiveHour,
    Weekly,
}

impl UsageAlertWindow {
    fn from_storage(value: &str) -> Option<Self> {
        match value {
            "five_hour" => Some(Self::FiveHour),
            "weekly" => Some(Self::Weekly),
            _ => None,
        }
    }

    fn as_storage(self) -> &'static str {
        match self {
            Self::FiveHour => "five_hour",
            Self::Weekly => "weekly",
        }
    }
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct UsageAlert {
    pub(crate) window: UsageAlertWindow,
    pub(crate) remaining_percent: u8,
}

impl UsageAlert {
    fn from_record(record: &ProviderAccountRecord) -> Option<Self> {
        let window = UsageAlertWindow::from_storage(record.usage_alert_window.as_deref()?)?;
        let remaining_percent = u8::try_from(record.usage_alert_threshold?).ok()?;
        (1..=100).contains(&remaining_percent).then_some(Self {
            window,
            remaining_percent,
        })
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub(crate) struct ProviderAccount {
    pub(crate) alias: String,
    #[serde(
        default,
        rename = "displayName",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) display_name: Option<String>,
    pub(crate) enabled: bool,
    #[serde(rename = "showUsage")]
    pub(crate) show_usage: bool,
    #[serde(
        default = "default_usage_window_visibility",
        rename = "showFiveHourUsage"
    )]
    pub(crate) show_five_hour_usage: bool,
    #[serde(
        default = "default_usage_window_visibility",
        rename = "showWeeklyUsage"
    )]
    pub(crate) show_weekly_usage: bool,
    #[serde(rename = "showThirdPartyUsage")]
    pub(crate) show_third_party_usage: bool,
    #[serde(rename = "usageAlert", skip_serializing_if = "Option::is_none")]
    pub(crate) usage_alert: Option<UsageAlert>,
    #[serde(rename = "providerKind")]
    pub(crate) provider_kind: String,
    #[serde(rename = "createdAt")]
    pub(crate) created_at: i64,
    pub(crate) email: Option<String>,
    #[serde(rename = "accountType")]
    pub(crate) account_type: ProviderAccountType,
    pub(crate) models: Vec<ProviderModel>,
    #[serde(
        default,
        rename = "visionModels",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub(crate) vision_models: Vec<String>,
    #[serde(rename = "modelsAvailable")]
    pub(crate) models_available: bool,
    #[serde(default, rename = "modelsStale")]
    pub(crate) models_stale: bool,
    #[serde(default, rename = "modelsReference")]
    pub(crate) models_reference: bool,
    #[serde(default, rename = "disabledModels")]
    pub(crate) disabled_models: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) custom: Option<custom::Config>,
}

fn default_usage_window_visibility() -> bool {
    true
}

impl ProviderAccount {
    fn from_record(
        record: ProviderAccountRecord,
        credential: Option<&CodexCredential>,
        models: Vec<ProviderModel>,
        models_available: bool,
    ) -> Self {
        let usage_alert = UsageAlert::from_record(&record);
        let vision_models = if record.provider_kind == xai::KIND {
            models
                .iter()
                .filter(|model| xai::supports_images(&model.id))
                .map(|model| model.id.clone())
                .collect()
        } else {
            Vec::new()
        };
        Self {
            alias: record.alias,
            display_name: record.display_name,
            enabled: record.enabled,
            show_usage: record.show_usage,
            show_five_hour_usage: record.show_five_hour_usage,
            show_weekly_usage: record.show_weekly_usage,
            show_third_party_usage: record.show_third_party_usage,
            usage_alert,
            provider_kind: record.provider_kind,
            created_at: record.created_at,
            email: credential.and_then(|value| value.email.clone()),
            account_type: credential
                .and_then(|value| value.plan_type.as_deref())
                .map_or(ProviderAccountType::Unknown, classify_account_type),
            models,
            vision_models,
            models_available,
            models_stale: false,
            models_reference: false,
            disabled_models: Vec::new(),
            custom: None,
        }
    }
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
pub(crate) struct CodexCredential {
    pub(crate) version: u8,
    pub(crate) access: String,
    pub(crate) refresh: String,
    pub(crate) expires: i64,
    #[serde(rename = "accountId")]
    pub(crate) account_id: String,
    #[serde(default)]
    pub(crate) email: Option<String>,
    #[serde(default, rename = "planType")]
    pub(crate) plan_type: Option<String>,
    #[serde(default, rename = "projectId", skip_serializing_if = "Option::is_none")]
    pub(crate) project_id: Option<String>,
    #[serde(skip)]
    pub(crate) custom: Option<custom::Config>,
    #[serde(skip)]
    pub(crate) inference_model: Option<ProviderModel>,
    #[cfg(test)]
    #[serde(skip)]
    pub(crate) test_responses_endpoint: Option<String>,
}

impl CodexCredential {
    pub(crate) fn is_xai(&self) -> bool {
        self.account_id.starts_with(xai::ACCOUNT_PREFIX)
    }

    pub(crate) fn new(
        access: impl Into<String>,
        refresh: impl Into<String>,
        expires: i64,
        account_id: impl Into<String>,
        email: Option<String>,
        plan_type: Option<String>,
    ) -> Self {
        Self {
            version: 1,
            access: access.into(),
            refresh: refresh.into(),
            expires,
            account_id: account_id.into(),
            email,
            plan_type,
            project_id: None,
            custom: None,
            inference_model: None,
            #[cfg(test)]
            test_responses_endpoint: None,
        }
    }
}
fn classify_account_type(plan_type: &str) -> ProviderAccountType {
    const ENTERPRISE_PLANS: [&str; 10] = [
        "business",
        "team",
        "enterprise",
        "edu",
        "education",
        "teacher",
        "teachers",
        "health",
        "gov",
        "government",
    ];
    const PERSONAL_PLANS: [&str; 5] = ["plus", "pro", "prolite", "free", "go"];

    let mut personal = false;
    for token in plan_type
        .split(|character: char| !character.is_ascii_alphanumeric())
        .filter(|token| !token.is_empty())
    {
        if ENTERPRISE_PLANS.contains(&token) {
            return ProviderAccountType::Enterprise;
        }
        personal |= PERSONAL_PLANS.contains(&token);
    }
    if personal {
        ProviderAccountType::Personal
    } else {
        ProviderAccountType::Unknown
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AliasValidationError {
    InvalidSuffix,
    InvalidAlias,
}

pub(crate) fn validate_alias_suffix(suffix: &str) -> Result<(), AliasValidationError> {
    let bytes = suffix.as_bytes();
    if !(1..=32).contains(&bytes.len()) {
        return Err(AliasValidationError::InvalidSuffix);
    }

    let mut previous_was_hyphen = false;
    for (index, byte) in bytes.iter().copied().enumerate() {
        let is_lowercase_ascii = byte.is_ascii_lowercase();
        let is_ascii_digit = byte.is_ascii_digit();
        if byte == b'-' {
            if index == 0 || previous_was_hyphen {
                return Err(AliasValidationError::InvalidSuffix);
            }
            previous_was_hyphen = true;
        } else if is_lowercase_ascii || is_ascii_digit {
            previous_was_hyphen = false;
        } else {
            return Err(AliasValidationError::InvalidSuffix);
        }
    }

    if previous_was_hyphen {
        return Err(AliasValidationError::InvalidSuffix);
    }
    Ok(())
}

pub(crate) fn validate_provider_alias(alias: &str) -> Result<(), AliasValidationError> {
    let suffix = alias
        .strip_prefix(OPENAI_CODEX_ALIAS_PREFIX)
        .or_else(|| alias.strip_prefix(XAI_OAUTH_ALIAS_PREFIX))
        .or_else(|| alias.strip_prefix("opencode-go-"))
        .ok_or(AliasValidationError::InvalidAlias)?;
    validate_alias_suffix(suffix).map_err(|_| AliasValidationError::InvalidAlias)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SecretStoreError {
    #[cfg(not(target_os = "macos"))]
    Unavailable,
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux", test))]
    OperationFailed,
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux", test))]
    Missing,
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    InvalidCredential,
}

pub(crate) trait SecretStore: Send + Sync {
    fn load(&self, alias: &str) -> Result<CodexCredential, SecretStoreError>;
    fn store(&self, alias: &str, credential: &CodexCredential) -> Result<(), SecretStoreError>;
    fn remove(&self, alias: &str) -> Result<(), SecretStoreError>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProviderAccountError {
    InvalidAlias(AliasValidationError),
    InvalidDisplayName,
    InvalidAccountId,
    DuplicateAccount,
    SecretStore(SecretStoreError),
    Database,
    SecretCleanup,
}

impl From<SecretStoreError> for ProviderAccountError {
    fn from(error: SecretStoreError) -> Self {
        Self::SecretStore(error)
    }
}

impl From<PersistenceError> for ProviderAccountError {
    fn from(_: PersistenceError) -> Self {
        Self::Database
    }
}

pub(crate) fn commit_provider_account(
    connection: &rusqlite::Connection,
    secret_store: &dyn SecretStore,
    alias: &str,
    credential: &CodexCredential,
    display_name: Option<&str>,
) -> Result<ProviderAccount, ProviderAccountError> {
    validate_provider_alias(alias).map_err(ProviderAccountError::InvalidAlias)?;
    let display_name = display_name
        .map(display_name::validate)
        .transpose()
        .map_err(|_| ProviderAccountError::InvalidDisplayName)?;
    if credential.account_id.is_empty() {
        return Err(ProviderAccountError::InvalidAccountId);
    }
    if credential.project_id.is_some() || !oauth_alias_matches(alias, credential) {
        return Err(ProviderAccountError::InvalidAccountId);
    }
    if persistence::provider_account_exists(connection, alias, &credential.account_id)? {
        return Err(ProviderAccountError::DuplicateAccount);
    }

    secret_store.store(alias, credential)?;
    let record = match persistence::insert_provider_account(
        connection,
        alias,
        &credential.account_id,
        display_name,
    ) {
        Ok(record) => record,
        Err(_) => {
            return match secret_store.remove(alias) {
                Ok(()) => Err(ProviderAccountError::Database),
                Err(_) => Err(ProviderAccountError::SecretCleanup),
            };
        }
    };

    Ok(ProviderAccount::from_record(
        record,
        Some(credential),
        Vec::new(),
        false,
    ))
}

fn oauth_alias_matches(alias: &str, credential: &CodexCredential) -> bool {
    if credential.is_xai() {
        alias.starts_with(XAI_OAUTH_ALIAS_PREFIX)
    } else {
        alias.starts_with(OPENAI_CODEX_ALIAS_PREFIX)
    }
}

#[cfg(test)]
pub(crate) fn disconnect_provider_account(
    connection: &rusqlite::Connection,
    secret_store: &dyn SecretStore,
    alias: &str,
) -> Result<(), ProviderAccountError> {
    custom::validate_alias(alias)
        .map_err(|_| ProviderAccountError::InvalidAlias(AliasValidationError::InvalidAlias))?;
    let transaction = connection
        .unchecked_transaction()
        .map_err(PersistenceError::from)?;
    finish_disconnect(transaction, secret_store, alias)
}

fn finish_disconnect(
    transaction: rusqlite::Transaction<'_>,
    secret_store: &dyn SecretStore,
    alias: &str,
) -> Result<(), ProviderAccountError> {
    // Prepare all database changes before touching the credential. A constraint
    // failure must never strand an account whose secret has already been removed.
    persistence::delete_provider_account(&transaction, alias)?;
    // Keychain authorizes reading and deletion separately. A denied read
    // only prevents taking the recovery copy. Deletion still needs to succeed.
    let backup = secret_store.load(alias).ok();
    secret_store.remove(alias)?;
    if transaction.commit().is_err() {
        if let Some(credential) = backup {
            secret_store
                .store(alias, &credential)
                .map_err(|_| ProviderAccountError::SecretCleanup)?;
        }
        return Err(ProviderAccountError::Database);
    }
    Ok(())
}

#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct KeychainSecretStore;

#[cfg(target_os = "macos")]
const ERR_SEC_ITEM_NOT_FOUND: i32 = -25300;

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
fn serialize_credential(credential: &CodexCredential) -> Result<Vec<u8>, SecretStoreError> {
    serde_json::to_vec(credential).map_err(|_| SecretStoreError::InvalidCredential)
}

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
fn deserialize_credential(value: &[u8]) -> Result<CodexCredential, SecretStoreError> {
    serde_json::from_slice(value).map_err(|_| SecretStoreError::InvalidCredential)
}

#[cfg(target_os = "macos")]
impl SecretStore for KeychainSecretStore {
    fn load(&self, alias: &str) -> Result<CodexCredential, SecretStoreError> {
        let value =
            security_framework::passwords::get_generic_password(secret_service(alias), alias)
                .map_err(|error| {
                    if error.code() == ERR_SEC_ITEM_NOT_FOUND {
                        SecretStoreError::Missing
                    } else {
                        SecretStoreError::OperationFailed
                    }
                })?;
        deserialize_credential(&value)
    }

    fn store(&self, alias: &str, credential: &CodexCredential) -> Result<(), SecretStoreError> {
        let value = serialize_credential(credential)?;
        security_framework::passwords::set_generic_password(secret_service(alias), alias, &value)
            .map_err(|_| SecretStoreError::OperationFailed)
    }

    fn remove(&self, alias: &str) -> Result<(), SecretStoreError> {
        macos_keychain::delete(secret_service(alias), alias)
            .map_err(|_| SecretStoreError::OperationFailed)
    }
}

#[cfg(target_os = "macos")]
fn secret_service(alias: &str) -> &'static str {
    if alias.starts_with(XAI_OAUTH_ALIAS_PREFIX) {
        crate::data_dir::keychain_service(XAI_KEYCHAIN_SERVICE, DEVELOPMENT_XAI_KEYCHAIN_SERVICE)
    } else if alias.starts_with("antigravity-") {
        crate::data_dir::keychain_service(
            ANTIGRAVITY_KEYCHAIN_SERVICE,
            DEVELOPMENT_ANTIGRAVITY_KEYCHAIN_SERVICE,
        )
    } else {
        crate::data_dir::keychain_service(KEYCHAIN_SERVICE, DEVELOPMENT_KEYCHAIN_SERVICE)
    }
}

// Windows/Linux: provider credentials live in the shared native vault. One namespace
// keyed by alias covers OpenAI Codex, Antigravity and Custom — their aliases are
// already disjoint by prefix, so no per-provider service split is needed.
#[cfg(any(target_os = "windows", target_os = "linux"))]
const PROVIDER_NAMESPACE: &str = "provider-secrets";

#[cfg(any(target_os = "windows", target_os = "linux"))]
fn vault_error(error: crate::secrets::VaultError) -> SecretStoreError {
    match error {
        crate::secrets::VaultError::Unavailable => SecretStoreError::Unavailable,
        crate::secrets::VaultError::NotFound => SecretStoreError::Missing,
        crate::secrets::VaultError::OperationFailed => SecretStoreError::OperationFailed,
    }
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
impl SecretStore for KeychainSecretStore {
    fn load(&self, alias: &str) -> Result<CodexCredential, SecretStoreError> {
        let value = crate::secrets::load(PROVIDER_NAMESPACE, alias).map_err(vault_error)?;
        deserialize_credential(&value)
    }

    fn store(&self, alias: &str, credential: &CodexCredential) -> Result<(), SecretStoreError> {
        let value = serialize_credential(credential)?;
        crate::secrets::store(PROVIDER_NAMESPACE, alias, &value).map_err(vault_error)
    }

    fn remove(&self, alias: &str) -> Result<(), SecretStoreError> {
        crate::secrets::delete(PROVIDER_NAMESPACE, alias).map_err(vault_error)
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
impl SecretStore for KeychainSecretStore {
    fn load(&self, _alias: &str) -> Result<CodexCredential, SecretStoreError> {
        Err(SecretStoreError::Unavailable)
    }

    fn store(&self, _alias: &str, _credential: &CodexCredential) -> Result<(), SecretStoreError> {
        Err(SecretStoreError::Unavailable)
    }

    fn remove(&self, _alias: &str) -> Result<(), SecretStoreError> {
        Err(SecretStoreError::Unavailable)
    }
}

#[cfg(any(test, all(feature = "browser-probe", target_os = "linux")))]
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
};

#[cfg(any(test, all(feature = "browser-probe", target_os = "linux")))]
#[derive(Default)]
pub(crate) struct InMemorySecretStore {
    entries: Mutex<HashMap<String, CodexCredential>>,
    fail_loads: AtomicBool,
    fail_stores: AtomicBool,
    fail_removes: AtomicBool,
}

#[cfg(test)]
impl InMemorySecretStore {
    pub(crate) fn fail_load(&self, failed: bool) {
        self.fail_loads.store(failed, Ordering::Relaxed);
    }

    pub(crate) fn fail_store(&self, failed: bool) {
        self.fail_stores.store(failed, Ordering::Relaxed);
    }

    pub(crate) fn fail_remove(&self, failed: bool) {
        self.fail_removes.store(failed, Ordering::Relaxed);
    }
}

#[cfg(any(test, all(feature = "browser-probe", target_os = "linux")))]
impl SecretStore for InMemorySecretStore {
    fn load(&self, alias: &str) -> Result<CodexCredential, SecretStoreError> {
        if self.fail_loads.load(Ordering::Relaxed) {
            return Err(SecretStoreError::OperationFailed);
        }
        self.entries
            .lock()
            .map_err(|_| SecretStoreError::OperationFailed)?
            .get(alias)
            .cloned()
            .ok_or(SecretStoreError::Missing)
    }

    fn store(&self, alias: &str, credential: &CodexCredential) -> Result<(), SecretStoreError> {
        if self.fail_stores.load(Ordering::Relaxed) {
            return Err(SecretStoreError::OperationFailed);
        }
        self.entries
            .lock()
            .map_err(|_| SecretStoreError::OperationFailed)?
            .insert(alias.to_owned(), credential.clone());
        Ok(())
    }

    fn remove(&self, alias: &str) -> Result<(), SecretStoreError> {
        if self.fail_removes.load(Ordering::Relaxed) {
            return Err(SecretStoreError::OperationFailed);
        }
        self.entries
            .lock()
            .map_err(|_| SecretStoreError::OperationFailed)?
            .remove(alias);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::persistence::{initialize_database, list_provider_accounts};
    use rusqlite::Connection;

    fn connection() -> Connection {
        let mut connection = Connection::open_in_memory().expect("in-memory SQLite");
        initialize_database(&mut connection).expect("database migration");
        connection
    }

    fn credential(account_id: &str) -> CodexCredential {
        CodexCredential::new(
            "access-token",
            "refresh-token",
            1_735_689_600_000,
            account_id,
            None,
            None,
        )
    }

    // The production credential path on Windows: serialize -> DPAPI vault ->
    // deserialize. InMemorySecretStore tests never exercise this seam, which is
    // exactly where the store returned Unavailable before the vault landed.
    #[cfg(target_os = "windows")]
    #[test]
    fn windows_provider_store_round_trips_a_real_credential_via_dpapi() {
        let store = KeychainSecretStore;
        // Unique per run so concurrent/parallel tests never collide on one key.
        let alias = format!("openai-codex-test-{}", crate::library::new_id().unwrap());
        let original = credential("account-dpapi");

        store.store(&alias, &original).expect("DPAPI store");
        let loaded = store.load(&alias).expect("DPAPI load");
        // CodexCredential has PartialEq but no Debug on purpose: a credential
        // must never be printable in a failure message.
        assert!(
            loaded == original,
            "DPAPI round-trip changed the credential"
        );

        // Overwrite proves replacement, not append, on the same key.
        let rotated = CodexCredential::new(
            "rotated-token",
            "rotated-refresh",
            1_800_000_000_000,
            "account-dpapi",
            Some("person@example.com".to_string()),
            None,
        );
        store.store(&alias, &rotated).expect("DPAPI overwrite");
        assert!(
            store.load(&alias).expect("reload") == rotated,
            "overwrite lost the rotated credential"
        );

        store.remove(&alias).expect("DPAPI remove");
        assert!(store.load(&alias).is_err());
        // Removing an absent key stays idempotent for disconnect.
        store.remove(&alias).expect("idempotent remove");
    }

    #[test]
    fn alias_validation_enforces_the_full_suffix_contract() {
        let max_suffix = "a".repeat(32);
        for suffix in ["1", "pessoal", "empresa", "a-b", max_suffix.as_str()] {
            validate_alias_suffix(suffix).expect("valid suffix");
            let alias = format!("{OPENAI_CODEX_ALIAS_PREFIX}{suffix}");
            assert_eq!(alias, format!("{OPENAI_CODEX_ALIAS_PREFIX}{suffix}"));
            validate_provider_alias(&alias).expect("valid full alias");
        }

        let too_long_suffix = "a".repeat(33);
        for suffix in ["", "A", "a b", "-a", "a-", "a--b", "a_b", "á"] {
            assert!(validate_alias_suffix(suffix).is_err());
        }
        assert!(validate_alias_suffix(&too_long_suffix).is_err());
        assert!(validate_provider_alias("openai-codex-pessoal/").is_err());
    }

    #[test]
    fn opencode_go_aliases_share_the_subscription_suffix_contract() {
        for alias in ["opencode-go-pessoal", "opencode-go-a-b", "opencode-go-1"] {
            assert!(validate_provider_alias(alias).is_ok(), "{alias}");
        }
        for alias in [
            "opencode-go-",
            "opencode-go-A",
            "opencode-go-pessoal/",
            "opencode-go-../pessoal",
            "opencode-go-a--b",
            "custom-pessoal",
        ] {
            assert!(validate_provider_alias(alias).is_err(), "{alias}");
        }
    }

    #[test]
    fn duplicate_alias_and_account_id_are_rejected_before_secret_storage() {
        let connection = connection();
        let secrets = InMemorySecretStore::default();
        commit_provider_account(
            &connection,
            &secrets,
            "openai-codex-one",
            &credential("account-one"),
            None,
        )
        .expect("account commit");

        assert!(matches!(
            commit_provider_account(
                &connection,
                &secrets,
                "openai-codex-one",
                &credential("account-two"),
                None
            ),
            Err(ProviderAccountError::DuplicateAccount)
        ));
        assert!(matches!(
            commit_provider_account(
                &connection,
                &secrets,
                "openai-codex-two",
                &credential("account-one"),
                None
            ),
            Err(ProviderAccountError::DuplicateAccount)
        ));
        assert!(matches!(
            secrets.load("openai-codex-two"),
            Err(SecretStoreError::Missing)
        ));
    }

    #[test]
    fn secret_store_failure_leaves_metadata_empty() {
        let connection = connection();
        let secrets = InMemorySecretStore::default();
        secrets.fail_store(true);

        let result = commit_provider_account(
            &connection,
            &secrets,
            "openai-codex-one",
            &credential("account-one"),
            None,
        );

        assert!(matches!(
            result,
            Err(ProviderAccountError::SecretStore(
                SecretStoreError::OperationFailed
            ))
        ));
        assert!(list_provider_accounts(&connection)
            .expect("account list")
            .is_empty());
    }

    #[test]
    fn database_failure_removes_the_new_secret() {
        let connection = connection();
        connection
            .execute_batch(
                "CREATE TRIGGER reject_provider_account_insert
                 BEFORE INSERT ON provider_accounts
                 BEGIN SELECT RAISE(ABORT, 'test failure'); END;",
            )
            .expect("failure trigger");
        let secrets = InMemorySecretStore::default();

        let result = commit_provider_account(
            &connection,
            &secrets,
            "openai-codex-one",
            &credential("account-one"),
            None,
        );

        assert!(matches!(result, Err(ProviderAccountError::Database)));
        assert!(matches!(
            secrets.load("openai-codex-one"),
            Err(SecretStoreError::Missing)
        ));
    }

    #[test]
    fn disconnect_removes_credentials_and_metadata_and_is_idempotent_when_missing() {
        let connection = connection();
        let secrets = InMemorySecretStore::default();
        commit_provider_account(
            &connection,
            &secrets,
            "openai-codex-one",
            &credential("account-one"),
            None,
        )
        .expect("account commit");

        disconnect_provider_account(&connection, &secrets, "openai-codex-one").expect("disconnect");
        assert!(list_provider_accounts(&connection)
            .expect("account list")
            .is_empty());
        assert!(matches!(
            secrets.load("openai-codex-one"),
            Err(SecretStoreError::Missing)
        ));

        disconnect_provider_account(&connection, &secrets, "openai-codex-one")
            .expect("idempotent disconnect");
    }

    #[test]
    fn failed_secret_removal_keeps_metadata() {
        let connection = connection();
        let secrets = InMemorySecretStore::default();
        commit_provider_account(
            &connection,
            &secrets,
            "openai-codex-one",
            &credential("account-one"),
            None,
        )
        .expect("account commit");
        secrets.fail_remove(true);

        assert!(matches!(
            disconnect_provider_account(&connection, &secrets, "openai-codex-one"),
            Err(ProviderAccountError::SecretStore(
                SecretStoreError::OperationFailed
            ))
        ));
        assert_eq!(
            list_provider_accounts(&connection)
                .expect("account list")
                .len(),
            1
        );
    }

    #[test]
    fn disconnect_deletes_an_unreadable_credential_when_the_vault_allows_removal() {
        let connection = connection();
        let secrets = InMemorySecretStore::default();
        commit_provider_account(
            &connection,
            &secrets,
            "openai-codex-one",
            &credential("account-one"),
            None,
        )
        .unwrap();
        secrets.fail_load(true);

        disconnect_provider_account(&connection, &secrets, "openai-codex-one").unwrap();

        secrets.fail_load(false);
        assert!(matches!(
            secrets.load("openai-codex-one"),
            Err(SecretStoreError::Missing)
        ));
        assert!(list_provider_accounts(&connection).unwrap().is_empty());
    }

    #[test]
    fn failed_database_deletion_preserves_the_credential() {
        let connection = connection();
        let secrets = InMemorySecretStore::default();
        commit_provider_account(
            &connection,
            &secrets,
            "openai-codex-one",
            &credential("account-one"),
            None,
        )
        .unwrap();
        connection.execute_batch("CREATE TRIGGER reject_account_delete BEFORE DELETE ON provider_accounts BEGIN SELECT RAISE(ABORT, 'test failure'); END;").unwrap();
        assert!(matches!(
            disconnect_provider_account(&connection, &secrets, "openai-codex-one"),
            Err(ProviderAccountError::Database)
        ));
        assert_eq!(
            secrets.load("openai-codex-one").unwrap().account_id,
            "account-one"
        );
        assert_eq!(list_provider_accounts(&connection).unwrap().len(), 1);
    }

    #[test]
    fn failed_credential_cleanup_rolls_back_model_replacements() {
        let connection = connection();
        let secrets = InMemorySecretStore::default();
        commit_provider_account(
            &connection,
            &secrets,
            "openai-codex-one",
            &credential("account-one"),
            None,
        )
        .unwrap();
        connection.execute("INSERT INTO web_search_config(id,account_alias,model,inherit_chat) VALUES(1,'openai-codex-one','original',0)", []).unwrap();
        secrets.fail_remove(true);
        let transaction = connection.unchecked_transaction().unwrap();
        transaction
            .execute(
                "UPDATE web_search_config SET account_alias='replacement',model='new'",
                [],
            )
            .unwrap();
        transaction
            .execute("UPDATE provider_bindings_revision SET revision=1", [])
            .unwrap();
        assert!(finish_disconnect(transaction, &secrets, "openai-codex-one").is_err());
        assert_eq!(
            connection
                .query_row("SELECT model FROM web_search_config", [], |row| row
                    .get::<_, String>(0))
                .unwrap(),
            "original"
        );
        assert_eq!(crate::model_bindings::revision(&connection).unwrap(), 0);
        assert!(secrets.load("openai-codex-one").is_ok());
    }

    #[test]
    fn failed_commit_restores_credential_and_database() {
        let connection = connection();
        let secrets = InMemorySecretStore::default();
        commit_provider_account(
            &connection,
            &secrets,
            "openai-codex-one",
            &credential("account-one"),
            None,
        )
        .unwrap();
        connection.execute_batch("CREATE TABLE commit_guard(alias TEXT REFERENCES provider_accounts(alias) DEFERRABLE INITIALLY DEFERRED); INSERT INTO commit_guard VALUES('openai-codex-one');").unwrap();
        assert!(matches!(
            disconnect_provider_account(&connection, &secrets, "openai-codex-one"),
            Err(ProviderAccountError::Database)
        ));
        assert!(secrets.load("openai-codex-one").is_ok());
        assert_eq!(list_provider_accounts(&connection).unwrap().len(), 1);
    }

    #[test]
    fn provider_metadata_does_not_serialize_account_id() {
        let account = ProviderAccount {
            alias: "openai-codex-one".to_owned(),
            display_name: None,
            enabled: true,
            show_usage: true,
            show_five_hour_usage: true,
            show_weekly_usage: true,
            show_third_party_usage: false,
            usage_alert: None,
            provider_kind: "openai-codex".to_owned(),
            created_at: 1_735_689_600,
            email: Some("person@example.com".to_owned()),
            account_type: ProviderAccountType::Personal,
            models: Vec::new(),
            vision_models: vec![],
            models_available: false,
            models_stale: false,
            models_reference: false,
            disabled_models: Vec::new(),
            custom: None,
        };
        let value = serde_json::to_value(account).expect("metadata JSON");
        assert!(value.get("accountId").is_none());
        assert_eq!(value["providerKind"], "openai-codex");
        assert_eq!(value["showFiveHourUsage"], true);
        assert_eq!(value["showWeeklyUsage"], true);
        assert_eq!(value["createdAt"], 1_735_689_600);
        let mut legacy = value;
        legacy.as_object_mut().unwrap().remove("showFiveHourUsage");
        legacy.as_object_mut().unwrap().remove("showWeeklyUsage");
        let restored: ProviderAccount = serde_json::from_value(legacy).unwrap();
        assert!(restored.show_five_hour_usage);
        assert!(restored.show_weekly_usage);
    }

    #[test]
    fn invalid_display_names_do_not_write_credentials_or_provider_rows() {
        let mut connection = rusqlite::Connection::open_in_memory().unwrap();
        initialize_database(&mut connection).unwrap();
        let secrets = InMemorySecretStore::default();
        let alias = "openai-codex-identity";
        for name in ["", "  ", "line\nbreak", &"💻".repeat(19)] {
            assert_eq!(
                commit_provider_account(
                    &connection,
                    &secrets,
                    alias,
                    &credential("identity"),
                    Some(name)
                ),
                Err(ProviderAccountError::InvalidDisplayName)
            );
            assert!(secrets.load(alias).is_err());
            assert!(list_provider_accounts(&connection).unwrap().is_empty());
        }
    }

    #[test]
    fn token_profile_extracts_subscription_metadata() {
        use base64::Engine;
        let payload = serde_json::json!({
            OPENAI_CODEX_AUTH_CLAIM: {
                "chatgpt_account_id": "ACCOUNT-ONE",
                "chatgpt_plan_type": "team"
            },
            OPENAI_CODEX_PROFILE_CLAIM: { "email": " Person@Example.COM " }
        });
        let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(serde_json::to_vec(&payload).expect("JWT payload"));
        let profile = token_profile(&format!("header.{payload}.signature"), None);

        assert_eq!(profile.account_id.as_deref(), Some("ACCOUNT-ONE"));
        assert_eq!(profile.email.as_deref(), Some("person@example.com"));
        assert_eq!(profile.plan_type.as_deref(), Some("team"));
        assert_eq!(
            classify_account_type(profile.plan_type.as_deref().expect("plan")),
            ProviderAccountType::Enterprise
        );
    }

    #[test]
    fn fast_capability_uses_only_the_selected_accounts_advertised_tiers() {
        for (metadata, expected) in [
            (
                serde_json::json!({"service_tiers":[{"id":"priority"}]}),
                true,
            ),
            (serde_json::json!({"service_tiers":[{"id":"fast"}]}), true),
            (serde_json::json!({"additional_speed_tiers":["fast"]}), true),
            (
                serde_json::json!({"service_tiers":[],"additional_speed_tiers":["fast"]}),
                false,
            ),
            (
                serde_json::json!({"service_tiers":null,"additional_speed_tiers":["fast"]}),
                false,
            ),
            (serde_json::json!({"service_tiers":[{"id":"flex"}]}), false),
            (serde_json::json!({"service_tiers":["priority"]}), false),
            (serde_json::json!({}), false),
        ] {
            let mut entry = metadata.clone();
            entry["slug"] = serde_json::json!("gpt-6.1-sol");
            let models = normalize_codex_models(&serde_json::json!({"models":[entry]})).unwrap();
            assert_eq!(models[0].supports_fast, expected, "{metadata}");
            assert_eq!(
                serde_json::to_value(&models[0]).unwrap()["supportsFast"],
                expected
            );
        }
        let legacy: ProviderModel = serde_json::from_value(serde_json::json!({
            "id":"gpt-6.1-sol", "name":"Model", "reasoningLevels":[], "defaultReasoningLevel":null
        }))
        .unwrap();
        assert!(!legacy.supports_fast);
    }

    #[test]
    fn codex_model_list_is_filtered_sorted_and_normalized() {
        let payload = serde_json::json!({
            "models": [
                {
                    "slug": "hidden-model",
                    "display_name": "Hidden",
                    "visibility": "hidden",
                    "priority": 0
                },
                {
                    "slug": "gpt-later",
                    "display_name": "GPT Later",
                    "default_reasoning_level": "none",
                    "priority": 20
                },
                {
                    "id": "gpt-first",
                    "display_name": "GPT First",
                    "supported_reasoning_levels": [{ "effort": "medium" }],
                    "priority": 10
                }
            ]
        });

        assert_eq!(
            normalize_codex_models(&payload),
            Some(vec![
                ProviderModel {
                    supports_fast: false,
                    id: "gpt-first".to_owned(),
                    name: "GPT First".to_owned(),
                    context_window: None,
                    reasoning_levels: vec!["medium".to_owned()],
                    default_reasoning_level: None,
                    multi_agent_reasoning_effort: None,
                },
                ProviderModel {
                    supports_fast: false,
                    id: "gpt-later".to_owned(),
                    name: "GPT Later".to_owned(),
                    context_window: None,
                    reasoning_levels: vec!["none".to_owned()],
                    default_reasoning_level: Some("none".to_owned()),
                    multi_agent_reasoning_effort: None,
                },
            ])
        );
    }

    #[test]
    fn codex_model_discovery_uses_jarvis_release_version() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("model endpoint");
        let base_url = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().expect("model request");
            socket
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .unwrap();
            let mut request = Vec::new();
            let mut buffer = [0; 1024];
            while !request.windows(4).any(|bytes| bytes == b"\r\n\r\n") {
                let count = socket.read(&mut buffer).expect("request bytes");
                assert!(count > 0 && request.len() < 16 * 1024);
                request.extend_from_slice(&buffer[..count]);
            }
            let request = String::from_utf8(request).expect("HTTP request");
            assert!(request.contains(&format!(
                "GET /codex/models?client_version={} HTTP/1.1",
                env!("CARGO_PKG_VERSION")
            )));
            assert!(request.contains(&format!("version: {}\r\n", env!("CARGO_PKG_VERSION"))));
            let payload = r#"{"models":[{"slug":"gpt-6-sol","display_name":"GPT-6-Sol","priority":2},{"slug":"gpt-6-luna","display_name":"GPT-6-Luna","priority":3}]}"#;
            write!(
                socket,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{payload}",
                payload.len()
            )
            .expect("model response");
        });

        let models = fetch_codex_models(
            &build_codex_client().unwrap(),
            &base_url,
            &credential("account-one"),
        )
        .expect("catalog");
        server.join().expect("model request assertion");
        assert_eq!(
            models
                .iter()
                .map(|model| model.id.as_str())
                .collect::<Vec<_>>(),
            ["gpt-6-sol", "gpt-6-luna"]
        );
    }

    #[test]
    fn malformed_catalog_does_not_retire_models_but_an_explicit_empty_catalog_does() {
        assert_eq!(
            normalize_codex_models(&serde_json::json!({"error": "temporary"})),
            None
        );
        assert_eq!(
            normalize_codex_models(&serde_json::json!({"models": []})),
            Some(Vec::new())
        );
        assert_eq!(
            normalize_codex_models(&serde_json::json!({"models": [{}]})),
            None
        );
    }

    #[test]
    fn model_ipc_preserves_reported_reasoning_levels_and_default() {
        let payload = serde_json::json!({ "models": [{
            "id": "model-one",
            "supported_reasoning_levels": ["low", { "effort": "medium" }, "xhigh", "medium", "future"],
            "default_reasoning_level": "medium"
        }] });
        let models = normalize_codex_models(&payload).expect("model catalog");
        assert_eq!(
            serde_json::to_value(models).expect("IPC JSON"),
            serde_json::json!([{
                "id": "model-one", "name": "model-one",
                "supportsFast": false,
                "reasoningLevels": ["low", "medium", "xhigh", "future"],
                "defaultReasoningLevel": "medium", "contextWindow": null
            }])
        );
    }

    #[test]
    fn codex_ultra_uses_catalog_override_or_an_ordinary_supported_preset() {
        for (levels, override_value, expected) in [
            (
                serde_json::json!(["low", "high", "xhigh", "max", "ultra"]),
                serde_json::json!("high"),
                "high",
            ),
            (
                serde_json::json!(["low", "max", "xhigh", "ultra"]),
                serde_json::Value::Null,
                "max",
            ),
            (
                serde_json::json!(["low", "xhigh", "ultra"]),
                serde_json::json!("high"),
                "xhigh",
            ),
            (
                serde_json::json!(["low", "xhigh", "ultra"]),
                serde_json::json!("ultra"),
                "xhigh",
            ),
            (
                serde_json::json!(["low", "ultra"]),
                serde_json::json!("<invalid>"),
                "low",
            ),
            (
                serde_json::json!(["ultra"]),
                serde_json::Value::Null,
                "medium",
            ),
            (serde_json::json!([]), serde_json::Value::Null, "medium"),
        ] {
            let models = normalize_codex_models(&serde_json::json!({"models":[{
                "id":"model", "supported_reasoning_levels":levels,
                "multi_agent_reasoning_effort":override_value,
            }]}))
            .unwrap();
            let cached: ProviderModel =
                serde_json::from_value(serde_json::to_value(&models[0]).unwrap()).unwrap();
            assert_eq!(cached.codex_ultra_effort(), expected);
            assert_eq!(
                serde_json::to_value(&cached.reasoning_levels).unwrap(),
                levels
            );
        }
    }

    #[test]
    fn model_metadata_is_optional_in_legacy_catalogs_and_not_saved_with_credentials() {
        let legacy = serde_json::json!({
            "id":"model", "name":"Model", "reasoningLevels":["high", "ultra"],
            "defaultReasoningLevel":"ultra",
        });
        let mut model: ProviderModel = serde_json::from_value(legacy).unwrap();
        assert_eq!(model.codex_ultra_effort(), "high");
        model.multi_agent_reasoning_effort = Some("high".into());
        assert_eq!(
            serde_json::to_value(&model).unwrap()["multiAgentReasoningEffort"],
            "high"
        );
        let mut credential = CodexCredential::new("synthetic", "", 0, "fixture", None, None);
        credential.inference_model = Some(model);
        let stored = serde_json::to_value(&credential).unwrap();
        assert!(stored.get("inference_model").is_none());
        assert!(serde_json::from_value::<CodexCredential>(stored)
            .unwrap()
            .inference_model
            .is_none());
    }

    #[test]
    fn context_window_uses_only_a_positive_reported_integer() {
        for (value, expected) in [
            (serde_json::json!(128000), Some(128000)),
            (serde_json::json!(0), None),
            (serde_json::json!(-1), None),
            (serde_json::json!(128.5), None),
            (serde_json::json!("128000"), None),
            (serde_json::Value::Null, None),
        ] {
            let models = normalize_codex_models(&serde_json::json!({"models":[{
                "id":"model", "context_window":value
            }]}))
            .unwrap();
            assert_eq!(models[0].context_window, expected);
            assert_eq!(
                serde_json::to_value(&models[0]).unwrap()["contextWindow"],
                serde_json::json!(expected)
            );
        }
    }

    #[test]
    fn catalog_context_prefers_the_normal_window_then_uses_the_reported_maximum() {
        let catalog = serde_json::json!({"models":[
            {"slug":"with-standard","context_window":272000,"max_context_window":872000,"priority":1},
            {"slug":"max-only","max_context_window":872000,"priority":2},
            {"slug":"invalid-max","max_context_window":0,"priority":3},
        ]});
        let models = normalize_codex_models(&catalog).unwrap();
        assert_eq!(models[0].context_window, Some(272000));
        assert_eq!(models[1].context_window, Some(872000));
        assert_eq!(models[2].context_window, None);
    }

    #[test]
    fn reasoning_default_does_not_add_an_option_missing_from_an_explicit_list() {
        for levels in [
            serde_json::json!(["low", "medium"]),
            serde_json::json!([]),
            serde_json::json!(false),
        ] {
            let payload = serde_json::json!({ "models": [{
                "id": "model-one", "supported_reasoning_levels": levels,
                "default_reasoning_level": "high"
            }] });
            let models = normalize_codex_models(&payload).expect("model catalog");
            assert_eq!(models[0].default_reasoning_level, None);
            assert!(!models[0]
                .reasoning_levels
                .iter()
                .any(|level| level == "high"));
        }
    }

    #[test]
    fn reasoning_uses_only_reported_default_when_the_list_is_absent() {
        let payload = serde_json::json!({ "models": [
            { "id": "model-one", "default_reasoning_level": "minimal" },
            { "id": "model-two" }
        ] });
        let models = normalize_codex_models(&payload).expect("model catalog");
        assert_eq!(models[0].reasoning_levels, ["minimal"]);
        assert_eq!(
            models[0].default_reasoning_level.as_deref(),
            Some("minimal")
        );
        assert!(models[1].reasoning_levels.is_empty());
        assert_eq!(models[1].default_reasoning_level, None);
    }

    #[test]
    fn reasoning_filters_malformed_entries_and_retains_explicit_none() {
        let payload = serde_json::json!({ "models": [{
            "id": "model-one",
            "supported_reasoning_levels": [null, 1, {}, { "effort": false }, "", "<html>", "a".repeat(33),
                { "effort": " none " }, "minimal", "max", "ultra"],
            "default_reasoning_level": "none"
        }] });
        let models = normalize_codex_models(&payload).expect("model catalog");
        assert_eq!(
            models[0].reasoning_levels,
            ["none", "minimal", "max", "ultra"]
        );
        assert_eq!(models[0].default_reasoning_level.as_deref(), Some("none"));
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProviderError {
    pub code: String,
    pub message: String,
}
impl From<PersistenceError> for ProviderError {
    fn from(_: PersistenceError) -> Self {
        Self::database()
    }
}

impl ProviderError {
    pub(crate) fn new(code: &'static str, message: &'static str) -> Self {
        Self {
            code: code.to_owned(),
            message: message.to_owned(),
        }
    }

    fn invalid_alias() -> Self {
        Self::new(
            "invalid_alias",
            "O alias do provedor não segue o formato permitido.",
        )
    }

    fn internal() -> Self {
        Self::new(
            "internal_error",
            "Não foi possível concluir a conexão do provedor.",
        )
    }

    fn database() -> Self {
        Self::new("database", "Não foi possível acessar as contas conectadas.")
    }

    fn from_account_error(error: ProviderAccountError) -> Self {
        match error {
            ProviderAccountError::InvalidAlias(_) => Self::invalid_alias(),
            ProviderAccountError::InvalidDisplayName => Self::new(
                "invalid_display_name",
                "Informe um nome de exibição de 1–18 caracteres, sem quebras de linha.",
            ),
            ProviderAccountError::InvalidAccountId => Self::new(
                "malformed_token",
                "A conta do provedor não foi identificada.",
            ),
            ProviderAccountError::DuplicateAccount => {
                Self::new("duplicate_account", "Esta conta já está conectada.")
            }
            #[cfg(target_os = "linux")]
            ProviderAccountError::SecretStore(_) => {
                Self::new("secret_store", crate::secrets::RECOVERY_MESSAGE)
            }
            #[cfg(not(any(target_os = "macos", target_os = "linux")))]
            ProviderAccountError::SecretStore(SecretStoreError::Unavailable) => Self::new(
                "secret_store",
                "O armazenamento seguro não está disponível neste sistema.",
            ),
            #[cfg(all(
                not(target_os = "linux"),
                any(target_os = "macos", target_os = "windows", test)
            ))]
            ProviderAccountError::SecretStore(_) => Self::new(
                "secret_store",
                "Não foi possível salvar a credencial com segurança.",
            ),
            ProviderAccountError::Database => Self::database(),
            ProviderAccountError::SecretCleanup => Self::new(
                "secret_store",
                "Não foi possível desfazer o armazenamento seguro após uma falha.",
            ),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OpenAiCodexConnectionStart {
    #[serde(rename = "flowId")]
    pub flow_id: String,
    #[serde(rename = "authorizationUrl")]
    pub authorization_url: String,
    #[serde(rename = "userCode", skip_serializing_if = "Option::is_none")]
    pub user_code: Option<String>,
}

pub(crate) const OPENAI_CODEX_CLIENT_ID: &str = "app_EMoamEEZ73f0CkXaXp7hrann";
pub(crate) const OPENAI_CODEX_AUTHORIZE_URL: &str = "https://auth.openai.com/oauth/authorize";
pub(crate) const OPENAI_CODEX_TOKEN_URL: &str = "https://auth.openai.com/oauth/token";
pub(crate) const OPENAI_CODEX_SCOPE: &str = "openid profile email offline_access";
const OPENAI_CODEX_AUTH_CLAIM: &str = "https://api.openai.com/auth";
const OPENAI_CODEX_CALLBACK_ROUTE: &str = "/auth/callback";
const OPENAI_CODEX_CALLBACK_PORTS: [u16; 2] = [1455, 1457];
const OPENAI_CODEX_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10 * 60);

#[derive(Clone)]
struct OAuthEndpoints {
    authorize_url: String,
    token_url: String,
    allow_http: bool,
}

impl OAuthEndpoints {
    fn production() -> Self {
        Self {
            authorize_url: OPENAI_CODEX_AUTHORIZE_URL.to_owned(),
            token_url: OPENAI_CODEX_TOKEN_URL.to_owned(),
            allow_http: false,
        }
    }

    #[cfg(test)]
    fn test(authorize_url: impl Into<String>, token_url: impl Into<String>) -> Self {
        Self {
            authorize_url: authorize_url.into(),
            token_url: token_url.into(),
            allow_http: true,
        }
    }
}

struct OAuthFlow {
    id: String,
    alias: String,
    display_name: Option<String>,
    replacing: Option<ProviderAccountRecord>,
    cancelled: std::sync::atomic::AtomicBool,
    wait_started: std::sync::atomic::AtomicBool,
    commit_guard: std::sync::Mutex<()>,
    result: std::sync::Mutex<Option<Result<ProviderAccount, ProviderError>>>,
    result_ready: std::sync::Condvar,
}

enum OAuthMethod {
    Browser {
        listener: std::net::TcpListener,
        state: String,
        verifier: String,
        redirect_uri: String,
    },
    Xai(xai::DeviceLogin),
}

impl OAuthFlow {
    fn new(id: String, alias: String, display_name: Option<String>, replacing: Option<ProviderAccountRecord>) -> Self {
        Self {
            id, alias, display_name, replacing,
            cancelled: std::sync::atomic::AtomicBool::new(false),
            wait_started: std::sync::atomic::AtomicBool::new(false),
            commit_guard: std::sync::Mutex::new(()),
            result: std::sync::Mutex::new(None),
            result_ready: std::sync::Condvar::new(),
        }
    }

    fn complete(&self, result: Result<ProviderAccount, ProviderError>) {
        let Ok(mut stored) = self.result.lock() else {
            return;
        };
        if stored.is_none() {
            *stored = Some(result);
            self.result_ready.notify_all();
        }
    }

    fn wait(&self) -> Result<ProviderAccount, ProviderError> {
        let mut stored = self.result.lock().map_err(|_| ProviderError::internal())?;
        while stored.is_none() {
            stored = self
                .result_ready
                .wait(stored)
                .map_err(|_| ProviderError::internal())?;
        }
        stored.clone().ok_or_else(ProviderError::internal)?
    }

    fn is_pending(&self) -> bool {
        self.result
            .lock()
            .map(|stored| stored.is_none())
            .unwrap_or(false)
    }
}

struct OAuthManager {
    usage_cache: usage::UsageCache,
    credentials_guard: std::sync::Mutex<()>,
    active_flow: std::sync::Mutex<Option<String>>,
    flows: std::sync::Mutex<std::collections::HashMap<String, std::sync::Arc<OAuthFlow>>>,
    endpoints: OAuthEndpoints,
    callback_ports: Vec<u16>,
    timeout: std::time::Duration,
    secret_store: std::sync::Arc<dyn SecretStore>,
}

impl OAuthManager {
    fn new(
        endpoints: OAuthEndpoints,
        callback_ports: Vec<u16>,
        timeout: std::time::Duration,
        secret_store: std::sync::Arc<dyn SecretStore>,
    ) -> Self {
        Self {
            credentials_guard: std::sync::Mutex::new(()),
            usage_cache: Default::default(),
            active_flow: std::sync::Mutex::new(None),
            flows: std::sync::Mutex::new(std::collections::HashMap::new()),
            endpoints,
            callback_ports,
            timeout,
            secret_store,
        }
    }

    fn production(secret_store: std::sync::Arc<dyn SecretStore>) -> Self {
        Self::new(
            OAuthEndpoints::production(),
            OPENAI_CODEX_CALLBACK_PORTS.to_vec(),
            OPENAI_CODEX_TIMEOUT,
            secret_store,
        )
    }

    fn list_accounts(
        &self,
        app_state: &persistence::AppState,
        home_dir: &std::path::Path,
        client: Option<&reqwest::blocking::Client>,
    ) -> Result<Vec<ProviderAccount>, ProviderError> {
        // A background refresh must not queue behind a stalled credential
        // operation. Rendering the saved catalog never rotates credentials.
        let _guard = match self.credentials_guard.try_lock() {
            Ok(guard) => guard,
            Err(std::sync::TryLockError::WouldBlock) => {
                return catalog_cache::list(app_state, home_dir)
            }
            Err(std::sync::TryLockError::Poisoned(_)) => return Err(ProviderError::internal()),
        };
        let records = app_state
            .list_provider_accounts(home_dir)
            .map_err(|_| ProviderError::database())?;
        let cached = catalog_cache::list(app_state, home_dir).unwrap_or_default();
        let accounts: Vec<_> = records
            .iter()
            .cloned()
            .map(|record| {
                let account = if record.provider_kind == "opencode-go" {
                    opencode_go::account(app_state, home_dir, record)?
                } else if record.provider_kind == "custom" {
                    custom::account(app_state, home_dir, record)?
                } else {
                    account_details(record.clone(), self.secret_store.as_ref(), &self.endpoints, client)
                        .unwrap_or_else(|_| ProviderAccount::from_record(record, None, Vec::new(), false))
                };
                attach_model_exclusions(app_state, home_dir, retain_catalog(account, &cached))
            })
            .collect::<Result<_, _>>()?;
        catalog_cache::remember(home_dir, &records, &accounts);
        Ok(accounts)
    }

    fn refresh_models(
        &self,
        app_state: &persistence::AppState,
        home_dir: &std::path::Path,
        alias: Option<&str>,
        discover_go: impl FnOnce() -> Result<Vec<custom::Config>, ProviderError>,
    ) -> Result<Vec<ProviderAccount>, ProviderError> {
        let initial = app_state
            .list_provider_accounts(home_dir)
            .map_err(|_| ProviderError::database())?;
        let go_catalog = if initial.iter().any(|record| {
            record.enabled
                && record.provider_kind == "opencode-go"
                && alias.is_none_or(|selected| selected == record.alias)
        }) {
            match discover_go() {
                Ok(catalog) => Some(catalog),
                Err(error) if alias.is_some() => return Err(error),
                // One unavailable public catalog must not prevent refreshing
                // the other enabled providers.
                Err(_) => None,
            }
        } else {
            None
        };
        let _guard = self.credentials_guard.try_lock().map_err(|_| {
            ProviderError::new(
                "provider_busy",
                "Uma atualização de provedores já está em andamento. Aguarde e tente novamente.",
            )
        })?;
        let records = app_state
            .list_provider_accounts(home_dir)
            .map_err(|_| ProviderError::database())?;
        if alias.is_some_and(|selected| {
            !records.iter().any(|record| {
                record.alias == selected
                    && record.enabled
                    && matches!(
                        record.provider_kind.as_str(),
                        "openai-codex" | "opencode-go" | xai::KIND
                    )
            })
        }) {
            return Err(ProviderError::new(
                "account_unavailable",
                "Ative uma conta conectada para atualizar seus modelos.",
            ));
        }
        let client = build_codex_client().ok();
        let cached = catalog_cache::list(app_state, home_dir).unwrap_or_default();
        let accounts = records
            .iter()
            .filter(|record| {
                record.enabled
                    && matches!(
                        record.provider_kind.as_str(),
                        "openai-codex" | "opencode-go" | xai::KIND
                    )
                    && alias.is_none_or(|selected| record.alias == selected)
            })
            .cloned()
            .map(|record| {
                if record.provider_kind == "opencode-go" {
                    if let Some(catalog) = &go_catalog {
                        opencode_go::remember(app_state, home_dir, &record.alias, catalog)?;
                    }
                    let mut account = opencode_go::account(app_state, home_dir, record)?;
                    account.models_stale = go_catalog.is_none();
                    return attach_model_exclusions(app_state, home_dir, account);
                }
                let account = match account_details(
                    record.clone(),
                    self.secret_store.as_ref(),
                    &self.endpoints,
                    client.as_ref(),
                ) {
                    Ok(account) if account.models_reference => retain_catalog(account, &cached),
                    Ok(account) => account,
                    Err(error) if alias.is_some() => return Err(error),
                    Err(_) => ProviderAccount::from_record(record, None, Vec::new(), false),
                };
                attach_model_exclusions(app_state, home_dir, account)
            })
            .collect::<Result<Vec<_>, _>>()?;
        catalog_cache::remember(home_dir, &records, &accounts);
        Ok(accounts)
    }

    #[cfg(test)]
    fn disconnect_account(
        &self,
        app_state: &persistence::AppState,
        home_dir: &std::path::Path,
        alias: &str,
    ) -> Result<(), ProviderError> {
        let _guard = self
            .credentials_guard
            .lock()
            .map_err(|_| ProviderError::internal())?;
        disconnect_provider_account_with_state(
            app_state,
            home_dir,
            self.secret_store.as_ref(),
            alias,
        )
    }

    #[cfg(test)]
    fn begin(
        self: &std::sync::Arc<Self>,
        app_state: &persistence::AppState,
        home_dir: &std::path::Path,
        alias: &str,
    ) -> Result<OpenAiCodexConnectionStart, ProviderError> {
        self.begin_connection(app_state, home_dir, alias, false, None)
    }

    fn begin_connection(
        self: &std::sync::Arc<Self>,
        app_state: &persistence::AppState,
        home_dir: &std::path::Path,
        alias: &str,
        reauthorize: bool,
        display_name: Option<&str>,
    ) -> Result<OpenAiCodexConnectionStart, ProviderError> {
        validate_provider_alias(alias).map_err(|_| ProviderError::invalid_alias())?;
        let xai = alias.starts_with(XAI_OAUTH_ALIAS_PREFIX);
        if !xai && !alias.starts_with(OPENAI_CODEX_ALIAS_PREFIX) {
            return Err(ProviderError::invalid_alias());
        }
        let display_name = display_name
            .map(display_name::validate)
            .transpose()?
            .map(str::to_owned);

        let mut active = self
            .active_flow
            .lock()
            .map_err(|_| ProviderError::internal())?;
        if active.is_some() {
            return Err(ProviderError::new(
                "active_flow",
                "Já existe uma conexão em andamento.",
            ));
        }

        let existing = app_state
            .list_provider_accounts(home_dir)
            .map_err(|_| ProviderError::database())?;
        let replacing = existing.into_iter().find(|account| account.alias == alias);
        if reauthorize && replacing.is_none() {
            return Err(reauthorization::account_changed());
        }
        if !reauthorize && replacing.is_some() {
            return Err(ProviderError::new(
                "duplicate_account",
                "Este alias já está conectado.",
            ));
        }

        let flow_id = random_token(16)?;
        let (method, authorization_url, user_code) = if xai {
            let device = xai::DeviceLogin::start()?;
            let url = device.authorization_url.clone();
            let code = device.user_code.clone();
            (OAuthMethod::Xai(device), url, Some(code))
        } else {
            let (listener, port) = bind_callback_listener(&self.callback_ports)?;
            listener.set_nonblocking(true).map_err(|_| {
                ProviderError::new("port_unavailable", "As portas de retorno não estão disponíveis.")
            })?;
            let (verifier, challenge) = create_pkce()?;
            let state = random_token(32)?;
            let redirect_uri = format!("http://localhost:{port}{OPENAI_CODEX_CALLBACK_ROUTE}");
            let url = build_authorization_url(
                &self.endpoints.authorize_url,
                &redirect_uri,
                &challenge,
                &state,
            )?;
            (
                OAuthMethod::Browser {
                    listener,
                    state,
                    verifier,
                    redirect_uri,
                },
                url,
                None,
            )
        };

        let flow = std::sync::Arc::new(OAuthFlow::new(
            flow_id.clone(),
            alias.to_owned(),
            display_name,
            replacing,
        ));

        self.flows
            .lock()
            .map_err(|_| ProviderError::internal())?
            .insert(flow_id.clone(), flow.clone());
        *active = Some(flow_id.clone());
        drop(active);

        let manager = self.clone();
        let app_state = app_state.clone();
        let home_dir = home_dir.to_path_buf();
        if std::thread::Builder::new()
            .name("jarvis-provider-oauth".to_owned())
            .spawn(move || run_oauth_flow(manager, flow, method, app_state, home_dir))
            .is_err()
        {
            self.clear_active(&flow_id);
            if let Ok(mut flows) = self.flows.lock() {
                flows.remove(&flow_id);
            }
            return Err(ProviderError::internal());
        }

        Ok(OpenAiCodexConnectionStart {
            flow_id,
            authorization_url,
            user_code,
        })
    }

    fn flow(&self, flow_id: &str) -> Result<std::sync::Arc<OAuthFlow>, ProviderError> {
        self.flows
            .lock()
            .map_err(|_| ProviderError::internal())?
            .get(flow_id)
            .cloned()
            .ok_or_else(|| ProviderError::new("flow_not_found", "A conexão solicitada não existe."))
    }

    fn wait(&self, flow_id: &str) -> Result<ProviderAccount, ProviderError> {
        let flow = self.flow(flow_id)?;
        flow.wait_started
            .store(true, std::sync::atomic::Ordering::Release);
        let result = flow.wait();
        if let Ok(mut flows) = self.flows.lock() {
            flows.remove(flow_id);
        }
        result
    }

    fn cancel(&self, flow_id: &str) -> Result<(), ProviderError> {
        let flow = self
            .flows
            .lock()
            .map_err(|_| ProviderError::internal())?
            .get(flow_id)
            .cloned();
        let Some(flow) = flow else {
            return Ok(());
        };
        if flow.is_pending() {
            flow.cancelled
                .store(true, std::sync::atomic::Ordering::Release);
            let _commit_guard = flow
                .commit_guard
                .lock()
                .map_err(|_| ProviderError::internal())?;
            if flow.is_pending() {
                self.clear_active(flow_id);
                flow.complete(Err(ProviderError::new(
                    "cancelled",
                    "A conexão foi cancelada.",
                )));
            }
        }
        self.flows
            .lock()
            .map_err(|_| ProviderError::internal())?
            .remove(flow_id);
        Ok(())
    }

    fn clear_active(&self, flow_id: &str) {
        let Ok(mut active) = self.active_flow.lock() else {
            return;
        };
        if active.as_deref() == Some(flow_id) {
            *active = None;
        }
    }
}

#[derive(Clone)]
pub(crate) struct OpenAiCodexState {
    manager: std::sync::Arc<OAuthManager>,
}

impl Default for OpenAiCodexState {
    fn default() -> Self {
        Self {
            manager: std::sync::Arc::new(OAuthManager::production(std::sync::Arc::new(
                KeychainSecretStore,
            ))),
        }
    }
}

impl OpenAiCodexState {
    pub(crate) fn remove_retired_credentials(&self, state: &persistence::AppState, home: &std::path::Path) -> Result<(), PersistenceError> {
        let _guard = self.manager.credentials_guard.lock()
            .map_err(|_| PersistenceError::new("Unable to lock provider credentials"))?;
        let retired = state.with_connection(home, |db| -> Result<Vec<String>, PersistenceError> {
            let mut query = db.prepare("SELECT alias FROM retired_antigravity_credentials")?;
            let rows = query.query_map([], |record| record.get(0))?;
            Ok(rows.collect::<Result<_, _>>()?)
        })?;
        for alias in retired {
            let valid = alias.strip_prefix("antigravity-").is_some_and(|suffix| validate_alias_suffix(suffix).is_ok());
            if !valid || self.manager.secret_store.remove(&alias).is_ok() {
                state.with_connection(home, |db| -> Result<(), PersistenceError> {
                    db.execute("DELETE FROM retired_antigravity_credentials WHERE alias=?1", [&alias])?;
                    Ok(())
                })?;
            }
        }
        Ok(())
    }

    #[cfg(any(test, all(feature = "browser-probe", target_os = "linux")))]
    pub(crate) fn probe(
        state: &persistence::AppState,
        home: &std::path::Path,
        config: custom::Config,
    ) -> Result<Self, ProviderError> {
        let store = std::sync::Arc::new(InMemorySecretStore::default());
        state.with_connection(home, |db| custom::save_probe(db, store.as_ref(), &config))?;
        Ok(Self {
            manager: std::sync::Arc::new(OAuthManager::production(store)),
        })
    }

    /// Selecting a saved model uses public metadata; OAuth is resolved when sending.
    pub(crate) fn validate_model_choice(
        &self,
        state: &persistence::AppState,
        home: &std::path::Path,
        choice: &crate::agent::workflow::settings::ModelChoice,
    ) -> Result<(), ProviderError> {
        custom::validate_alias(&choice.account)?;
        let account = catalog_cache::list(state, home)?
            .into_iter()
            .find(|account| account.alias == choice.account)
            .ok_or_else(|| {
                ProviderError::new("account_missing", "A conta selecionada foi desconectada.")
            })?;
        if !account.enabled {
            return Err(ProviderError::new(
                "account_disabled",
                "Ative a conta nas configurações para usá-la.",
            ));
        }
        if !account.models_available {
            return Err(ProviderError::new(
                "catalog_unavailable",
                "Atualize os modelos da conta nas configurações para selecionar um modelo.",
            ));
        }
        let models = visible_models(account.models, &account.disabled_models);
        let selected = selected_model(&models, &choice.model, choice.reasoning.as_deref())?;
        validate_catalog_service_tier(
            account.provider_kind == "openai-codex",
            selected,
            choice.service_tier,
        )
    }

    /// Resolve app gateway credentials without selecting or rediscovering a model.
    /// Only an explicitly bound, enabled OpenAI Codex account is eligible.
    pub(crate) fn app_credential(
        &self,
        state: &persistence::AppState,
        home: &std::path::Path,
        alias: &str,
    ) -> Result<CodexCredential, ProviderError> {
        custom::validate_alias(alias)?;
        let _guard = self
            .manager
            .credentials_guard
            .lock()
            .map_err(|_| ProviderError::internal())?;
        let record = state
            .list_provider_accounts(home)
            .map_err(|_| ProviderError::database())?
            .into_iter()
            .find(|record| {
                record.alias == alias && record.enabled && record.provider_kind == "openai-codex"
            })
            .ok_or_else(|| {
                ProviderError::new(
                    "app_account_required",
                    "Selecione uma conta OpenAI Codex ativa para conectar o aplicativo.",
                )
            })?;
        let mut credential = self.manager.secret_store.load(alias).map_err(|_| {
            ProviderError::new(
                "credential_missing",
                "Reconecte a conta OpenAI Codex nas configurações.",
            )
        })?;
        if credential.account_id != record.account_id
            || credential.project_id.is_some()
            || credential.custom.is_some()
        {
            return Err(ProviderError::new(
                "account_mismatch",
                "Reconecte a conta OpenAI Codex selecionada.",
            ));
        }
        if credential.needs_refresh()? {
            credential = refresh_credential(&self.manager.endpoints, &credential)?;
            if credential.account_id != record.account_id || credential.project_id.is_some() {
                return Err(ProviderError::new(
                    "account_mismatch",
                    "A renovação retornou outra conta. Reconecte a conta desejada.",
                ));
            }
            self.manager
                .secret_store
                .store(alias, &credential)
                .map_err(|_| ProviderError::internal())?;
        }
        Ok(credential)
    }

    pub(crate) fn remove_with_updates<T>(
        &self,
        state: &persistence::AppState,
        home: &std::path::Path,
        alias: &str,
        update: impl FnOnce(&rusqlite::Connection) -> Result<T, ProviderError>,
    ) -> Result<T, ProviderError> {
        custom::validate_alias(alias)?;
        let _guard = self
            .manager
            .credentials_guard
            .lock()
            .map_err(|_| ProviderError::internal())?;
        state.with_connection(home, |connection| {
            let transaction = connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(|_| ProviderError::database())?;
            let result = update(&transaction)?;
            finish_disconnect(transaction, self.manager.secret_store.as_ref(), alias).map_err(|cause| match cause {
                ProviderAccountError::SecretStore(_) => ProviderError::new("provider_credential_removal", if cfg!(target_os = "macos") {
                    "Não foi possível remover a credencial do Acesso às Chaves do macOS. Verifique o acesso do Jarvis e tente novamente. O provedor e seus vínculos foram mantidos."
                } else {
                    "Não foi possível remover a credencial do armazenamento seguro. Verifique o acesso do Jarvis e tente novamente. O provedor e seus vínculos foram mantidos."
                }),
                _ => ProviderError::from_account_error(cause),
            })?;
            Ok(result)
        })
    }

    /// Resolve inference credentials under the same lock as refresh/disconnect.
    /// The returned secret never crosses IPC or enters the session journal.
    pub(crate) fn inference_credential(
        &self,
        state: &persistence::AppState,
        home: &std::path::Path,
        alias: &str,
        model: &str,
        reasoning: Option<&str>,
    ) -> Result<CodexCredential, ProviderError> {
        self.inference_model(state, home, alias, model, reasoning)
            .map(|(credential, _)| credential)
    }

    pub(crate) fn inference_model(
        &self,
        state: &persistence::AppState,
        home: &std::path::Path,
        alias: &str,
        model: &str,
        reasoning: Option<&str>,
    ) -> Result<(CodexCredential, ProviderModel), ProviderError> {
        let (mut credential, models) = self.credential_and_models(state, home, alias)?;
        let selected = selected_model(&models, model, reasoning)?;
        credential.inference_model = Some(selected.clone());
        if credential.account_id.starts_with("opencode-go:") {
            credential.custom = Some(opencode_go::model_config(state, home, alias, model)?);
        }
        Ok((credential, selected.clone()))
    }

    // Images uses its own API; it does not resolve the model through the chat catalog.
    pub(crate) fn image_credential(
        &self,
        state: &persistence::AppState,
        home: &std::path::Path,
        alias: &str,
    ) -> Result<CodexCredential, ProviderError> {
        let _guard = self.manager.credentials_guard.lock().map_err(|_| ProviderError::internal())?;
        let record = state.list_provider_accounts(home).map_err(|_| ProviderError::database())?
            .into_iter()
            .find(|account| account.alias == alias && account.enabled && account.provider_kind == "openai-codex")
            .ok_or_else(|| ProviderError::new("account_missing", "Selecione uma conta ChatGPT ativa para gerar imagens."))?;
        let credential = self.manager.secret_store.load(alias).map_err(|_| {
            ProviderError::new("credential_missing", "Reconecte a conta ChatGPT para gerar imagens.")
        })?;
        self.refresh_account_credential(&record, credential)
    }

    fn refresh_account_credential(
        &self,
        record: &ProviderAccountRecord,
        mut credential: CodexCredential,
    ) -> Result<CodexCredential, ProviderError> {
        if !credential.matches_account(record) {
            return Err(ProviderError::new(
                "account_mismatch",
                "Reconecte a conta selecionada nas configurações.",
            ));
        }
        if credential.needs_refresh()? {
            let refreshed = refresh_credential(&self.manager.endpoints, &credential)?;
            if !refreshed.matches_account(record) || refreshed.project_id != credential.project_id {
                return Err(ProviderError::new(
                    "account_mismatch",
                    "A renovação retornou outra conta. Reconecte a conta desejada.",
                ));
            }
            credential = refreshed;
            self.manager
                .secret_store
                .store(&record.alias, &credential)
                .map_err(|_| ProviderError::internal())?;
        }
        Ok(credential)
    }

    pub(crate) fn credential_and_models(
        &self,
        state: &persistence::AppState,
        home: &std::path::Path,
        alias: &str,
    ) -> Result<(CodexCredential, Vec<ProviderModel>), ProviderError> {
        custom::validate_alias(alias)?;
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
        if record.provider_kind == "opencode-go" {
            let credential =
                opencode_go::credential(state, home, self.manager.secret_store.as_ref(), alias)?;
            let account = opencode_go::account(state, home, record.clone())?;
            let disabled = state
                .with_connection(home, |db| {
                    persistence::list_provider_model_exclusions(db, alias)
                })
                .map_err(|_| ProviderError::database())?;
            return Ok((credential, visible_models(account.models, &disabled)));
        }
        let mut credential = self.manager.secret_store.load(alias).map_err(|_| {
            ProviderError::new(
                "credential_missing",
                if record.provider_kind == "custom" {
                    "Edite o provedor Custom e informe sua chave de API."
                } else {
                    "Reconecte a conta nas configurações para enviar mensagens."
                },
            )
        })?;
        if record.provider_kind == "custom" {
            if credential.account_id != record.account_id || credential.project_id.is_some() {
                return Err(ProviderError::new(
                    "account_mismatch",
                    "Revise a chave do provedor Custom.",
                ));
            }
            let config = custom::load(state, home, alias)?;
            let disabled = state
                .with_connection(home, |db| {
                    persistence::list_provider_model_exclusions(db, alias)
                })
                .map_err(|_| ProviderError::database())?;
            let models = visible_models(config.catalog(), &disabled);
            credential.custom = Some(config);
            return Ok((credential, models));
        }
        let credential = self.refresh_account_credential(record, credential)?;
        // OpenAI discovery must not gate inference for a previously known model.
        let models = match catalog_cache::list(state, home)?
            .into_iter()
            .find(|account| {
                account.alias == alias
                    && account.provider_kind == record.provider_kind
                    && account.models_available
            }) {
            Some(account) => account.models,
            None => {
                let client = build_codex_client().map_err(|_| ProviderError::internal())?;
                let (models, reference) = if credential.is_xai() {
                    let catalog = xai::fetch_models(&client, &credential)?;
                    (catalog.models, catalog.reference)
                } else {
                    (fetch_codex_models(&client, OPENAI_CODEX_BASE_URL, &credential).ok_or_else(|| {
                        ProviderError::new(
                            "catalog_unavailable",
                            "Não foi possível verificar os modelos da conta. Tente novamente.",
                        )
                    })?, false)
                };
                let mut account = ProviderAccount::from_record(record.clone(), Some(&credential), models.clone(), true);
                account.models_reference = reference;
                catalog_cache::remember(
                    home,
                    &records,
                    &[account],
                );
                models
            }
        };
        let disabled = state
            .with_connection(home, |db| {
                persistence::list_provider_model_exclusions(db, alias)
            })
            .map_err(|_| ProviderError::database())?;
        Ok((credential, visible_models(models, &disabled)))
    }
}

fn random_token(length: usize) -> Result<String, ProviderError> {
    let mut bytes = vec![0_u8; length];
    getrandom::fill(&mut bytes).map_err(|_| ProviderError::internal())?;
    use base64::Engine;
    Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes))
}

fn create_pkce() -> Result<(String, String), ProviderError> {
    let mut verifier_bytes = [0_u8; 64];
    getrandom::fill(&mut verifier_bytes).map_err(|_| ProviderError::internal())?;
    use base64::Engine;
    let verifier = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(verifier_bytes);
    use sha2::{Digest, Sha256};
    let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .encode(Sha256::digest(verifier.as_bytes()));
    Ok((verifier, challenge))
}

fn bind_callback_listener(ports: &[u16]) -> Result<(std::net::TcpListener, u16), ProviderError> {
    for port in ports {
        match std::net::TcpListener::bind(("127.0.0.1", *port)) {
            Ok(listener) => return Ok((listener, *port)),
            Err(_) => continue,
        }
    }
    Err(ProviderError::new(
        "port_unavailable",
        "As portas de retorno não estão disponíveis.",
    ))
}

fn build_authorization_url(
    authorize_url: &str,
    redirect_uri: &str,
    challenge: &str,
    state: &str,
) -> Result<String, ProviderError> {
    let mut url = url::Url::parse(authorize_url).map_err(|_| ProviderError::internal())?;
    {
        let mut query = url.query_pairs_mut();
        query
            .append_pair("response_type", "code")
            .append_pair("client_id", OPENAI_CODEX_CLIENT_ID)
            .append_pair("redirect_uri", redirect_uri)
            .append_pair("scope", OPENAI_CODEX_SCOPE)
            .append_pair("code_challenge", challenge)
            .append_pair("code_challenge_method", "S256")
            .append_pair("state", state)
            .append_pair("id_token_add_organizations", "true")
            .append_pair("codex_cli_simplified_flow", "true")
            .append_pair("originator", "jarvis");
    }
    Ok(url.to_string())
}

fn run_oauth_flow(
    manager: std::sync::Arc<OAuthManager>,
    flow: std::sync::Arc<OAuthFlow>,
    method: OAuthMethod,
    app_state: persistence::AppState,
    home_dir: std::path::PathBuf,
) {
    let result = run_oauth_flow_inner(&manager, &flow, method, &app_state, &home_dir);
    manager.clear_active(&flow.id);
    flow.complete(result);
}

fn run_oauth_flow_inner(
    manager: &OAuthManager,
    flow: &OAuthFlow,
    method: OAuthMethod,
    app_state: &persistence::AppState,
    home_dir: &std::path::Path,
) -> Result<ProviderAccount, ProviderError> {
    let credential = match method {
        OAuthMethod::Browser {
            listener,
            state,
            verifier,
            redirect_uri,
        } => {
            let code = wait_for_callback_route(
                listener,
                &state,
                &flow.cancelled,
                manager.timeout,
                OPENAI_CODEX_CALLBACK_ROUTE,
            )?;
            if flow.cancelled.load(std::sync::atomic::Ordering::Acquire) {
                return Err(ProviderError::new("cancelled", "A conexão foi cancelada."));
            }
            let token =
                exchange_authorization_code(&manager.endpoints, &code, &verifier, &redirect_uri)?;
            CodexCredential::new(
                token.access,
                token.refresh,
                token.expires,
                token.account_id,
                token.email,
                token.plan_type,
            )
        }
        OAuthMethod::Xai(device) => device.finish(flow)?,
    };
    let _commit_guard = flow
        .commit_guard
        .lock()
        .map_err(|_| ProviderError::internal())?;
    if flow.cancelled.load(std::sync::atomic::Ordering::Acquire) {
        let result = Err(ProviderError::new("cancelled", "A conexão foi cancelada."));
        flow.complete(result.clone());
        return result;
    }
    let _credentials_guard = manager
        .credentials_guard
        .lock()
        .map_err(|_| ProviderError::internal())?;
    if flow.cancelled.load(std::sync::atomic::Ordering::Acquire) {
        return Err(ProviderError::new("cancelled", "A conexão foi cancelada."));
    }
    let result = if let Some(expected) = &flow.replacing {
        app_state.with_connection(home_dir, |connection| {
            reauthorization::replace_account(
                connection,
                manager.secret_store.as_ref(),
                expected,
                &credential,
            )
        })
    } else {
        commit_provider_account_with_state(
            app_state,
            home_dir,
            manager.secret_store.as_ref(),
            &flow.alias,
            &credential,
            flow.display_name.as_deref(),
        )
    };
    if result.is_ok() {
        manager.usage_cache.invalidate(&flow.alias);
    }
    flow.complete(result.clone());
    result
}

enum CallbackEvent {
    Code(String),
    Denied,
    StateMismatch,
    Invalid,
    Continue,
}

fn wait_for_callback_route(
    listener: std::net::TcpListener,
    expected_state: &str,
    cancelled: &std::sync::atomic::AtomicBool,
    timeout: std::time::Duration,
    route: &str,
) -> Result<String, ProviderError> {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        if cancelled.load(std::sync::atomic::Ordering::Acquire) {
            return Err(ProviderError::new("cancelled", "A conexão foi cancelada."));
        }
        if std::time::Instant::now() >= deadline {
            return Err(ProviderError::new(
                "timeout",
                "A conexão expirou antes da autenticação.",
            ));
        }

        match listener.accept() {
            Ok((mut stream, _)) => match process_callback_route(&mut stream, expected_state, route)
            {
                CallbackEvent::Code(code) => return Ok(code),
                CallbackEvent::Denied => {
                    return Err(ProviderError::new("denied", "A autorização foi recusada."));
                }
                CallbackEvent::StateMismatch => {
                    return Err(ProviderError::new(
                        "callback_state",
                        "A validação da autenticação falhou.",
                    ));
                }
                CallbackEvent::Invalid | CallbackEvent::Continue => continue,
            },
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            Err(_) => {
                return Err(ProviderError::new(
                    "callback_error",
                    "Não foi possível receber o retorno da autenticação.",
                ));
            }
        }
    }
}

fn process_callback_route(
    stream: &mut std::net::TcpStream,
    expected_state: &str,
    route: &str,
) -> CallbackEvent {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_millis(250)));
    let request = match read_http_request(stream) {
        Ok(request) => request,
        Err(()) => {
            write_html_response(stream, "400 Bad Request", "Não foi possível ler o retorno.");
            return CallbackEvent::Continue;
        }
    };

    let Some(request_line) = request.lines().next() else {
        write_html_response(stream, "400 Bad Request", "Retorno inválido.");
        return CallbackEvent::Continue;
    };
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default();
    let target = parts.next().unwrap_or_default();
    if method != "GET" || !target.starts_with('/') {
        write_html_response(stream, "404 Not Found", "Rota não encontrada.");
        return CallbackEvent::Continue;
    }

    let Ok(url) = url::Url::parse(&format!("http://localhost{target}")) else {
        write_html_response(stream, "400 Bad Request", "Retorno inválido.");
        return CallbackEvent::Continue;
    };
    if url.path() != route {
        write_html_response(stream, "404 Not Found", "Rota não encontrada.");
        return CallbackEvent::Continue;
    }

    let states = url
        .query_pairs()
        .filter(|(key, _)| key == "state")
        .map(|(_, value)| value.into_owned())
        .collect::<Vec<_>>();
    if states.len() != 1 || states[0] != expected_state {
        write_html_response(
            stream,
            "400 Bad Request",
            "A validação da autenticação falhou.",
        );
        return CallbackEvent::StateMismatch;
    }

    if url
        .query_pairs()
        .any(|(key, value)| key == "error" && !value.is_empty())
    {
        write_html_response(stream, "400 Bad Request", "A autorização foi recusada.");
        return CallbackEvent::Denied;
    }

    let code = url
        .query_pairs()
        .find(|(key, value)| key == "code" && !value.is_empty())
        .map(|(_, value)| value.into_owned());
    let Some(code) = code else {
        write_html_response(
            stream,
            "400 Bad Request",
            "O retorno não contém um código válido.",
        );
        return CallbackEvent::Invalid;
    };

    write_html_response(
        stream,
        "200 OK",
        "Autenticação recebida. Você pode fechar esta janela.",
    );
    CallbackEvent::Code(code)
}

fn read_http_request(stream: &mut std::net::TcpStream) -> Result<String, ()> {
    use std::io::Read;
    let mut bytes = Vec::with_capacity(1024);
    let mut chunk = [0_u8; 1024];
    while bytes.len() < 16 * 1024 {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => {
                bytes.extend_from_slice(&chunk[..read]);
                if bytes.windows(4).any(|window| window == b"\r\n\r\n") {
                    break;
                }
            }
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::Interrupted | std::io::ErrorKind::WouldBlock
                ) =>
            {
                continue
            }
            Err(_) => return Err(()),
        }
    }
    if bytes.len() >= 16 * 1024 || !bytes.windows(4).any(|window| window == b"\r\n\r\n") {
        return Err(());
    }
    String::from_utf8(bytes).map_err(|_| ())
}

/// The current Jarvis mark, embedded once as a data URI. The callback page is
/// served by a throwaway local listener with no static assets, so the logo must
/// travel inline. The raw PNG ships in the binary, not a base64 source literal,
/// and the encoding runs at most once per process.
fn embedded_logo_data_uri() -> &'static str {
    use base64::Engine;
    use std::sync::LazyLock;
    static LOGO: LazyLock<String> = LazyLock::new(|| {
        format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD
                .encode(include_bytes!("../icons/128x128.png"))
        )
    });
    &LOGO
}

pub(crate) fn render_callback_html(status: &str, body: &str) -> String {
    let is_success = status.starts_with("200");
    let (accent_bar, badge_class, badge_icon, badge_text, heading, description, info_text) =
        if is_success {
            (
                "linear-gradient(90deg, #56b6c2, #61afef, #98c379)",
                "badge-success",
                concat!(
                    "<svg viewBox=\"0 0 16 16\" width=\"14\" height=\"14\" fill=\"none\" ",
                    "stroke=\"#98c379\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\">",
                    "<circle cx=\"8\" cy=\"8\" r=\"7\"/><path d=\"m5 8 2 2 4-4\"/></svg>"
                ),
                "Autenticação recebida",
                "Conexão autorizada",
                "Volte ao Jarvis para concluir a conexão da conta.",
                "Você pode fechar esta aba com segurança e voltar ao aplicativo.",
            )
        } else {
            (
                "linear-gradient(90deg, #e06c75, #e5c07b)",
                "badge-error",
                concat!(
                    "<svg viewBox=\"0 0 16 16\" width=\"14\" height=\"14\" fill=\"none\" ",
                    "stroke=\"#e06c75\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\">",
                    "<circle cx=\"8\" cy=\"8\" r=\"7\"/><path d=\"M8 5v4M8 11.5h.01\"/></svg>"
                ),
                "Falha na requisição",
                "Não foi possível autenticar",
                body,
                "Retorne ao Jarvis para tentar iniciar uma nova conexão.",
            )
        };

    let logo = embedded_logo_data_uri();
    format!(
        r##"<!DOCTYPE html>
<html lang="pt-BR">
<head>
  <meta charset="UTF-8">
  <meta name="viewport" content="width=device-width, initial-scale=1.0">
  <title>Jarvis — Autenticação</title>
  <style>
    * {{ box-sizing: border-box; margin: 0; padding: 0; }}
    body {{
      background-color: #282c34;
      background-image: radial-gradient(ellipse 80% 50% at 50% -20%, rgba(97, 175, 239, 0.12), rgba(40, 44, 52, 0));
      color: #abb2bf;
      font-family: 'Roboto', -apple-system, BlinkMacSystemFont, 'Segoe UI', system-ui, sans-serif;
      display: flex;
      align-items: center;
      justify-content: center;
      min-height: 100vh;
      padding: 24px;
      -webkit-font-smoothing: antialiased;
    }}
    .card {{
      background: #21252b;
      border: 1px solid #3e4451;
      border-radius: 16px;
      padding: 40px 32px;
      max-width: 440px;
      width: 100%;
      text-align: center;
      display: flex;
      flex-direction: column;
      align-items: center;
      box-shadow: 0 24px 48px -12px rgba(0, 0, 0, 0.55), 0 0 0 1px rgba(62, 68, 81, 0.4);
      position: relative;
      overflow: hidden;
    }}
    .accent-bar {{
      position: absolute;
      top: 0;
      left: 0;
      right: 0;
      height: 3px;
      background: {accent_bar};
    }}
    .logo-container {{
      display: flex;
      align-items: center;
      justify-content: center;
      width: 72px;
      height: 72px;
      border-radius: 18px;
      background: #1e2227;
      border: 1px solid #3e4451;
      margin-bottom: 20px;
      flex-shrink: 0;
      box-shadow: 0 8px 16px -4px rgba(0, 0, 0, 0.35);
    }}
    .status-badge {{
      display: inline-flex;
      align-items: center;
      gap: 6px;
      padding: 4px 14px;
      border-radius: 9999px;
      font-size: 12px;
      font-weight: 500;
      margin-bottom: 16px;
    }}
    .badge-success {{
      background: rgba(152, 195, 121, 0.12);
      color: #98c379;
      border: 1px solid rgba(152, 195, 121, 0.3);
    }}
    .badge-error {{
      background: rgba(224, 108, 117, 0.12);
      color: #e06c75;
      border: 1px solid rgba(224, 108, 117, 0.3);
    }}
    h1 {{
      font-size: 20px;
      font-weight: 600;
      color: #e6e6e6;
      margin-bottom: 8px;
      letter-spacing: -0.01em;
    }}
    .desc {{
      font-size: 14px;
      line-height: 1.5;
      color: #abb2bf;
      margin-bottom: 22px;
    }}
    .callout {{
      width: 100%;
      background: #1e2227;
      border: 1px solid rgba(62, 68, 81, 0.7);
      border-radius: 10px;
      padding: 12px 16px;
    }}
  </style>
</head>
<body>
  <div class="card">
    <div class="accent-bar"></div>
    <div class="logo-container">
      <img src="{logo}" alt="Jarvis" width="52" height="52" style="display:block;border-radius:14px;" />
    </div>
    <div class="status-badge {badge_class}">
      {badge_icon}
      <span>{badge_text}</span>
    </div>
    <h1>{heading}</h1>
    <p class="desc">{description}</p>
    <div class="callout">{info_text}</div>
  </div>
</body>
</html>"##
    )
}

fn write_html_response(stream: &mut std::net::TcpStream, status: &str, body: &str) {
    use std::io::Write;
    let html = render_callback_html(status, body);
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}",
        html.len()
    );
    let _ = stream.write_all(response.as_bytes());
}

struct OAuthToken {
    access: String,
    refresh: String,
    expires: i64,
    account_id: String,
    email: Option<String>,
    plan_type: Option<String>,
}

#[derive(Default)]
struct TokenProfile {
    account_id: Option<String>,
    email: Option<String>,
    plan_type: Option<String>,
}

fn decode_jwt_payload(token: &str) -> Option<serde_json::Value> {
    let mut parts = token.split('.');
    let _header = parts.next()?;
    let payload = parts.next()?.trim_end_matches('=');
    let _signature = parts.next()?;
    if payload.is_empty() || parts.next().is_some() {
        return None;
    }

    use base64::Engine;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload)
        .ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn bounded_claim(value: Option<&serde_json::Value>, max_length: usize) -> Option<String> {
    let value = value?.as_str()?.trim();
    if value.is_empty() || value.len() > max_length {
        return None;
    }
    Some(value.to_owned())
}

fn normalized_claim(value: Option<&serde_json::Value>, max_length: usize) -> Option<String> {
    bounded_claim(value, max_length).map(|value| value.to_lowercase())
}

fn token_profile(access_token: &str, id_token: Option<&str>) -> TokenProfile {
    let access = decode_jwt_payload(access_token);
    let identity = id_token.and_then(decode_jwt_payload);
    let access_auth = access
        .as_ref()
        .and_then(|value| value.get(OPENAI_CODEX_AUTH_CLAIM));
    let identity_auth = identity
        .as_ref()
        .and_then(|value| value.get(OPENAI_CODEX_AUTH_CLAIM));
    let access_profile = access
        .as_ref()
        .and_then(|value| value.get(OPENAI_CODEX_PROFILE_CLAIM));
    let identity_profile = identity
        .as_ref()
        .and_then(|value| value.get(OPENAI_CODEX_PROFILE_CLAIM));

    TokenProfile {
        account_id: bounded_claim(
            access_auth
                .and_then(|value| value.get("chatgpt_account_id"))
                .or_else(|| identity_auth.and_then(|value| value.get("chatgpt_account_id"))),
            256,
        ),
        email: normalized_claim(
            access_profile
                .and_then(|value| value.get("email"))
                .or_else(|| identity_profile.and_then(|value| value.get("email"))),
            320,
        ),
        plan_type: normalized_claim(
            access_auth
                .and_then(|value| value.get("chatgpt_plan_type"))
                .or_else(|| identity_auth.and_then(|value| value.get("chatgpt_plan_type"))),
            64,
        ),
    }
}

pub(crate) fn current_time_millis() -> Result<i64, ProviderError> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| ProviderError::internal())?
        .as_millis();
    i64::try_from(now).map_err(|_| ProviderError::internal())
}

fn request_oauth_token(
    endpoints: &OAuthEndpoints,
    form: String,
    stored: Option<&CodexCredential>,
) -> Result<OAuthToken, ProviderError> {
    let endpoint = url::Url::parse(&endpoints.token_url).map_err(|_| {
        ProviderError::new("token_exchange", "O endpoint de autenticação é inválido.")
    })?;
    if !endpoints.allow_http && endpoint.scheme() != "https" {
        return Err(ProviderError::new(
            "token_exchange",
            "O endpoint de autenticação não usa uma conexão segura.",
        ));
    }

    let client = reqwest::blocking::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(30))
        .connect_timeout(std::time::Duration::from_secs(8))
        .build()
        .map_err(|_| {
            ProviderError::new(
                "token_exchange",
                "Não foi possível trocar o código de autenticação.",
            )
        })?;
    let response = client
        .post(endpoint)
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body(form)
        .send()
        .map_err(|_| {
            ProviderError::new(
                "token_exchange",
                "Não foi possível trocar o código de autenticação.",
            )
        })?;
    use std::io::Read;
    const MAX_TOKEN_RESPONSE: u64 = 128 * 1024;
    let status = response.status();
    let mut body = Vec::new();
    response
        .take(MAX_TOKEN_RESPONSE + 1)
        .read_to_end(&mut body)
        .map_err(|_| {
            ProviderError::new("malformed_token", "A resposta de autenticação é inválida.")
        })?;
    let value = (body.len() as u64 <= MAX_TOKEN_RESPONSE)
        .then(|| serde_json::from_slice::<serde_json::Value>(&body).ok())
        .flatten();
    if !status.is_success() {
        let code = value.as_ref().and_then(|value| {
            value
                .pointer("/error/code")
                .and_then(serde_json::Value::as_str)
                .or_else(|| value["error"].as_str())
                .or_else(|| value["code"].as_str())
        });
        if stored.is_some()
            && matches!(status.as_u16(), 400 | 401)
            && matches!(
                code,
                Some(
                    "invalid_grant"
                        | "refresh_token_expired"
                        | "refresh_token_reused"
                        | "refresh_token_invalidated"
                )
            )
        {
            return Err(ProviderError::new(
                "provider_reauthentication_required",
                "A sessão desta conta expirou ou foi revogada. Reconecte a conta nas configurações do Jarvis para continuar.",
            ));
        }
        return Err(ProviderError::new(
            "token_exchange",
            "O servidor recusou a autenticação.",
        ));
    }
    let value = value.ok_or_else(|| {
        ProviderError::new("malformed_token", "A resposta de autenticação é inválida.")
    })?;
    let access = value
        .get("access_token")
        .and_then(serde_json::Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| {
            ProviderError::new(
                "malformed_token",
                "A resposta de autenticação não contém os campos necessários.",
            )
        })?;
    let refresh = value
        .get("refresh_token")
        .and_then(serde_json::Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .or_else(|| stored.map(|credential| credential.refresh.clone()))
        .ok_or_else(|| {
            ProviderError::new(
                "malformed_token",
                "A resposta de autenticação não contém os campos necessários.",
            )
        })?;
    let expires_in = value
        .get("expires_in")
        .and_then(serde_json::Value::as_f64)
        .filter(|value| value.is_finite() && *value >= 0.0)
        .ok_or_else(|| {
            ProviderError::new(
                "malformed_token",
                "A resposta de autenticação não contém os campos necessários.",
            )
        })?;
    let expires_delta = (expires_in * 1000.0).round();
    if expires_delta > i64::MAX as f64 {
        return Err(ProviderError::new(
            "malformed_token",
            "A resposta de autenticação contém um prazo inválido.",
        ));
    }
    let expires = current_time_millis()?
        .checked_add(expires_delta as i64)
        .ok_or_else(|| {
            ProviderError::new(
                "malformed_token",
                "A resposta de autenticação contém um prazo inválido.",
            )
        })?;
    let profile = token_profile(
        &access,
        value.get("id_token").and_then(serde_json::Value::as_str),
    );
    let account_id = profile
        .account_id
        .or_else(|| stored.map(|credential| credential.account_id.clone()))
        .ok_or_else(|| {
            ProviderError::new(
                "malformed_token",
                "A conta do provedor não foi identificada.",
            )
        })?;

    Ok(OAuthToken {
        access,
        refresh,
        expires,
        account_id,
        email: profile
            .email
            .or_else(|| stored.and_then(|credential| credential.email.clone())),
        plan_type: profile
            .plan_type
            .or_else(|| stored.and_then(|credential| credential.plan_type.clone())),
    })
}

fn exchange_authorization_code(
    endpoints: &OAuthEndpoints,
    code: &str,
    verifier: &str,
    redirect_uri: &str,
) -> Result<OAuthToken, ProviderError> {
    let mut form = url::form_urlencoded::Serializer::new(String::new());
    form.append_pair("grant_type", "authorization_code")
        .append_pair("client_id", OPENAI_CODEX_CLIENT_ID)
        .append_pair("code", code)
        .append_pair("code_verifier", verifier)
        .append_pair("redirect_uri", redirect_uri);
    request_oauth_token(endpoints, form.finish(), None)
}

fn refresh_credential(
    endpoints: &OAuthEndpoints,
    credential: &CodexCredential,
) -> Result<CodexCredential, ProviderError> {
    if credential.is_xai() {
        return xai::refresh(credential);
    }
    if credential.project_id.is_some() {
        return Err(ProviderError::new("account_missing", "A conta antiga do Antigravity foi removida."));
    }
    let mut form = url::form_urlencoded::Serializer::new(String::new());
    form.append_pair("grant_type", "refresh_token")
        .append_pair("client_id", OPENAI_CODEX_CLIENT_ID)
        .append_pair("refresh_token", &credential.refresh);
    let token = request_oauth_token(endpoints, form.finish(), Some(credential))?;
    Ok(CodexCredential::new(
        token.access,
        token.refresh,
        token.expires,
        token.account_id,
        token.email,
        token.plan_type,
    ))
}
fn build_codex_client() -> Result<reqwest::blocking::Client, reqwest::Error> {
    reqwest::blocking::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(15))
        .connect_timeout(std::time::Duration::from_secs(8))
        .build()
}

fn codex_json(
    client: &reqwest::blocking::Client,
    base_url: &str,
    path: &str,
    credential: &CodexCredential,
    include_model_headers: bool,
) -> Option<serde_json::Value> {
    let mut url = url::Url::parse(&format!("{}/{path}", base_url.trim_end_matches('/'))).ok()?;
    if include_model_headers {
        url.query_pairs_mut()
            .append_pair("client_version", OPENAI_CODEX_CLIENT_VERSION);
    }

    let mut request = client
        .get(url)
        .header("Authorization", format!("Bearer {}", credential.access))
        .header("accept", "application/json")
        .header("chatgpt-account-id", &credential.account_id);
    if include_model_headers {
        request = request
            .header("OpenAI-Beta", "responses=experimental")
            .header("originator", "codex_cli_rs")
            .header("version", OPENAI_CODEX_CLIENT_VERSION);
    }
    let response = request.send().ok()?;
    if !response.status().is_success() {
        return None;
    }

    use std::io::Read;
    const MAX_RESPONSE_BYTES: u64 = 2 * 1024 * 1024;
    let mut bytes = Vec::new();
    response
        .take(MAX_RESPONSE_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_RESPONSE_BYTES {
        return None;
    }
    serde_json::from_slice(&bytes).ok()
}

fn non_empty_model_string(value: Option<&serde_json::Value>) -> Option<&str> {
    let value = value?.as_str()?.trim();
    if value.is_empty() || value.len() > 256 {
        return None;
    }
    Some(value)
}

fn reasoning_level(value: Option<&serde_json::Value>) -> Option<&str> {
    non_empty_model_string(value).filter(|level| {
        level.len() <= 32
            && level.bytes().all(|byte| {
                byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'_')
            })
    })
}

fn model_reasoning(
    entry: &serde_json::Map<String, serde_json::Value>,
) -> (Vec<String>, Option<String>) {
    let default = reasoning_level(entry.get("default_reasoning_level"));
    let mut levels = Vec::new();
    match entry.get("supported_reasoning_levels") {
        Some(serde_json::Value::Array(values)) => {
            for value in values {
                let Some(level) = reasoning_level(value.get("effort").or(Some(value))) else {
                    continue;
                };
                if !levels.contains(&level) {
                    levels.push(level);
                }
            }
        }
        // A reported default is the only known option when the list is absent.
        None => levels.extend(default),
        Some(_) => {}
    }
    let default = default.filter(|level| levels.contains(level));
    (
        levels.into_iter().map(str::to_owned).collect(),
        default.map(str::to_owned),
    )
}

fn model_supports_fast(entry: &serde_json::Map<String, serde_json::Value>) -> bool {
    // The account catalog is authoritative. An explicit empty/invalid tier list
    // must not fall back to deprecated metadata or a model-name guess.
    if let Some(tiers) = entry.get("service_tiers") {
        return tiers.as_array().is_some_and(|tiers| {
            tiers.iter().any(|tier| {
                matches!(
                    tier.get("id").and_then(serde_json::Value::as_str),
                    Some("priority" | "fast")
                )
            })
        });
    }
    entry
        .get("additional_speed_tiers")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|tiers| {
            tiers
                .iter()
                .any(|tier| matches!(tier.as_str(), Some("fast" | "priority")))
        })
}

fn normalize_codex_models(payload: &serde_json::Value) -> Option<Vec<ProviderModel>> {
    let payload = payload.as_object()?;
    let entries = payload
        .get("models")
        .or_else(|| payload.get("data"))?
        .as_array()?;
    let mut seen = std::collections::HashSet::with_capacity(entries.len());
    let mut models = Vec::with_capacity(entries.len());
    let mut recognized = false;

    for entry in entries {
        let Some(entry) = entry.as_object() else {
            continue;
        };
        let Some(id) = non_empty_model_string(entry.get("slug"))
            .or_else(|| non_empty_model_string(entry.get("id")))
        else {
            continue;
        };
        recognized = true;
        let visibility = non_empty_model_string(entry.get("visibility"));
        if visibility.is_some_and(|value| {
            value.eq_ignore_ascii_case("hide") || value.eq_ignore_ascii_case("hidden")
        }) || !seen.insert(id.to_owned())
        {
            continue;
        }
        let name = non_empty_model_string(entry.get("display_name")).unwrap_or(id);
        let priority = entry
            .get("priority")
            .and_then(serde_json::Value::as_f64)
            .filter(|value| value.is_finite())
            .unwrap_or(f64::MAX);
        let (reasoning_levels, default_reasoning_level) = model_reasoning(entry);
        models.push((
            priority,
            ProviderModel {
                supports_fast: model_supports_fast(entry),
                id: id.to_owned(),
                name: name.to_owned(),
                reasoning_levels,
                default_reasoning_level,
                multi_agent_reasoning_effort: reasoning_level(
                    entry.get("multi_agent_reasoning_effort"),
                )
                .map(str::to_owned),
                context_window: ["context_window", "max_context_window"]
                    .into_iter()
                    .filter_map(|key| entry.get(key).and_then(serde_json::Value::as_u64))
                    .find(|value| *value > 0 && *value <= 9_007_199_254_740_991),
            },
        ));
    }

    if !entries.is_empty() && !recognized {
        return None;
    }
    models.sort_by(|left, right| {
        left.0
            .total_cmp(&right.0)
            .then_with(|| left.1.id.cmp(&right.1.id))
    });
    Some(models.into_iter().map(|(_, model)| model).collect())
}

fn fetch_codex_models(
    client: &reqwest::blocking::Client,
    base_url: &str,
    credential: &CodexCredential,
) -> Option<Vec<ProviderModel>> {
    for path in ["codex/models", "models"] {
        let Some(payload) = codex_json(client, base_url, path, credential, true) else {
            continue;
        };
        if let Some(models) = normalize_codex_models(&payload) {
            return Some(models);
        }
    }
    None
}

fn fetch_plan_type(
    client: &reqwest::blocking::Client,
    base_url: &str,
    credential: &CodexCredential,
) -> Option<String> {
    let payload = codex_json(client, base_url, "wham/usage", credential, false)?;
    normalized_claim(payload.get("plan_type"), 64)
}

fn attach_model_exclusions(
    app_state: &persistence::AppState,
    home_dir: &std::path::Path,
    mut account: ProviderAccount,
) -> Result<ProviderAccount, ProviderError> {
    account.disabled_models = app_state
        .with_connection(home_dir, |db| {
            persistence::list_provider_model_exclusions(db, &account.alias)
        })
        .map_err(|_| ProviderError::database())?;
    Ok(account)
}

fn visible_models(mut models: Vec<ProviderModel>, disabled: &[String]) -> Vec<ProviderModel> {
    models.retain(|model| !disabled.contains(&model.id));
    models
}

fn retain_catalog(mut account: ProviderAccount, cached: &[ProviderAccount]) -> ProviderAccount {
    if account.enabled && (!account.models_available || account.models_reference) {
        if let Some(previous) = cached.iter().find(|previous| {
            previous.alias == account.alias
                && previous.models_available
                && (!account.models_reference || !previous.models_reference)
        }) {
            account.models.clone_from(&previous.models);
            account.vision_models.clone_from(&previous.vision_models);
            account.models_available = true;
            account.models_reference = previous.models_reference;
            account.models_stale = true;
            if account.email.is_none() {
                account.email.clone_from(&previous.email);
                account.account_type = previous.account_type;
            }
        }
    }
    account
}

fn account_details(
    record: ProviderAccountRecord,
    secret_store: &dyn SecretStore,
    endpoints: &OAuthEndpoints,
    client: Option<&reqwest::blocking::Client>,
) -> Result<ProviderAccount, ProviderError> {
    let xai = record.provider_kind == xai::KIND;
    let Ok(mut credential) = secret_store.load(&record.alias) else {
        if xai && record.enabled && client.is_some() {
            return Err(ProviderError::new(
                "credential_missing",
                "Reautorize a conta xAI nas configurações.",
            ));
        }
        return Ok(ProviderAccount::from_record(
            record,
            None,
            Vec::new(),
            false,
        ));
    };
    if !credential.matches_account(&record) {
        if xai && record.enabled && client.is_some() {
            return Err(ProviderError::new(
                "account_mismatch",
                "Reautorize a conta xAI selecionada.",
            ));
        }
        return Ok(ProviderAccount::from_record(
            record,
            None,
            Vec::new(),
            false,
        ));
    }
    if !record.enabled {
        return Ok(ProviderAccount::from_record(
            record,
            Some(&credential),
            Vec::new(),
            false,
        ));
    }
    if xai {
        let Some(client) = client else {
            return Ok(ProviderAccount::from_record(
                record,
                Some(&credential),
                Vec::new(),
                false,
            ));
        };
        if credential.needs_refresh()? {
            let renewed = xai::refresh(&credential)?;
            secret_store
                .store(&record.alias, &renewed)
                .map_err(|_| ProviderError::internal())?;
            credential = renewed;
        }
        let catalog = xai::fetch_models(client, &credential)?;
        let mut account =
            ProviderAccount::from_record(record, Some(&credential), catalog.models, true);
        account.models_reference = catalog.reference;
        return Ok(account);
    }
    let original = serde_json::to_vec(&credential).ok();
    let profile = token_profile(&credential.access, None);
    credential.email = credential.email.or(profile.email);
    credential.plan_type = credential.plan_type.or(profile.plan_type);

    if current_time_millis().is_ok_and(|now| credential.expires <= now + 60_000) {
        if let Some(refreshed) =
            refresh_credential(endpoints, &credential)
                .ok()
                .filter(|refreshed| {
                    refreshed.matches_account(&record)
                        && refreshed.project_id == credential.project_id
                })
        {
            credential = refreshed;
        }
    }

    let models = client.and_then(|client| {
        if credential.project_id.is_none() && credential.plan_type.is_none() {
            credential.plan_type = fetch_plan_type(client, OPENAI_CODEX_BASE_URL, &credential);
        }
        fetch_codex_models(client, OPENAI_CODEX_BASE_URL, &credential)
    });
    if serde_json::to_vec(&credential).ok() != original {
        let _ = secret_store.store(&record.alias, &credential);
    }
    let models_available = models.is_some();
    Ok(ProviderAccount::from_record(
        record,
        Some(&credential),
        models.unwrap_or_default(),
        models_available,
    ))
}

fn commit_provider_account_with_state(
    app_state: &persistence::AppState,
    home_dir: &std::path::Path,
    secret_store: &dyn SecretStore,
    alias: &str,
    credential: &CodexCredential,
    display_name: Option<&str>,
) -> Result<ProviderAccount, ProviderError> {
    app_state
        .with_connection(home_dir, |connection| {
            commit_provider_account(connection, secret_store, alias, credential, display_name)
        })
        .map_err(ProviderError::from_account_error)
}

#[cfg(test)]
fn disconnect_provider_account_with_state(
    app_state: &persistence::AppState,
    home_dir: &std::path::Path,
    secret_store: &dyn SecretStore,
    alias: &str,
) -> Result<(), ProviderError> {
    app_state
        .with_connection(home_dir, |connection| {
            disconnect_provider_account(connection, secret_store, alias)
        })
        .map_err(ProviderError::from_account_error)
}

fn home_dir(app: &tauri::AppHandle) -> Result<std::path::PathBuf, ProviderError> {
    use tauri::Manager;
    app.path().home_dir().map_err(|_| {
        ProviderError::new(
            "home_directory_error",
            "Não foi possível acessar o diretório da aplicação.",
        )
    })
}

#[tauri::command]
pub async fn list_provider_accounts(
    app: tauri::AppHandle,
    persistence_state: tauri::State<'_, persistence::AppState>,
    oauth_state: tauri::State<'_, OpenAiCodexState>,
    cached: Option<bool>,
) -> Result<Vec<ProviderAccount>, ProviderError> {
    let home_dir = home_dir(&app)?;
    let persistence_state = persistence_state.inner().clone();
    let manager = oauth_state.manager.clone();
    tauri::async_runtime::spawn_blocking(move || {
        if cached == Some(true) {
            return catalog_cache::list(&persistence_state, &home_dir);
        }
        let client = build_codex_client().ok();
        manager.list_accounts(&persistence_state, &home_dir, client.as_ref())
    })
    .await
    .map_err(|_| ProviderError::internal())?
}

#[tauri::command]
pub async fn refresh_provider_models(
    app: tauri::AppHandle,
    persistence_state: tauri::State<'_, persistence::AppState>,
    oauth_state: tauri::State<'_, OpenAiCodexState>,
    alias: Option<String>,
) -> Result<Vec<ProviderAccount>, ProviderError> {
    if let Some(alias) = alias.as_deref() {
        custom::validate_alias(alias)?;
    }
    let home = home_dir(&app)?;
    let state = persistence_state.inner().clone();
    let manager = oauth_state.manager.clone();
    tauri::async_runtime::spawn_blocking(move || {
        manager.refresh_models(&state, &home, alias.as_deref(), opencode_go::discover)
    })
    .await
    .map_err(|_| ProviderError::internal())?
}

fn update_provider_model_enabled(
    state: &persistence::AppState,
    home: &std::path::Path,
    alias: &str,
    model_id: &str,
    enabled: bool,
) -> Result<Vec<String>, ProviderError> {
    custom::validate_alias(alias)?;
    if model_id.is_empty() || model_id.len() > 256 || model_id.chars().any(char::is_control) {
        return Err(ProviderError::new(
            "invalid_model",
            "Selecione um modelo válido da conta.",
        ));
    }
    state.with_connection(home, |db| {
        let exists: bool = db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM provider_accounts WHERE alias = ?1)",
                [alias],
                |row| row.get(0),
            )
            .map_err(|_| ProviderError::database())?;
        if !exists {
            return Err(ProviderError::new(
                "account_missing",
                "A conta não está mais cadastrada.",
            ));
        }
        if enabled {
            db.execute(
                "DELETE FROM provider_model_exclusions WHERE account_alias = ?1 AND model_id = ?2",
                rusqlite::params![alias, model_id],
            )
        } else {
            db.execute(
                "INSERT OR IGNORE INTO provider_model_exclusions(account_alias, model_id) VALUES (?1, ?2)",
                rusqlite::params![alias, model_id],
            )
        }
        .map_err(|_| ProviderError::database())?;
        persistence::list_provider_model_exclusions(db, alias).map_err(|_| ProviderError::database())
    })
}

#[tauri::command]
pub async fn set_provider_model_enabled(
    app: tauri::AppHandle,
    persistence_state: tauri::State<'_, persistence::AppState>,
    alias: String,
    model_id: String,
    enabled: bool,
) -> Result<Vec<String>, ProviderError> {
    let home = home_dir(&app)?;
    let state = persistence_state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        update_provider_model_enabled(&state, &home, &alias, &model_id, enabled)
    })
    .await
    .map_err(|_| ProviderError::internal())?
}

#[tauri::command]
pub async fn begin_openai_codex_connection(
    app: tauri::AppHandle,
    persistence_state: tauri::State<'_, persistence::AppState>,
    oauth_state: tauri::State<'_, OpenAiCodexState>,
    alias: String,
    display_name: Option<String>,
) -> Result<OpenAiCodexConnectionStart, ProviderError> {
    if !alias.starts_with(OPENAI_CODEX_ALIAS_PREFIX) {
        return Err(ProviderError::invalid_alias());
    }
    let home_dir = home_dir(&app)?;
    let persistence_state = persistence_state.inner().clone();
    let manager = oauth_state.manager.clone();
    tauri::async_runtime::spawn_blocking(move || {
        manager.begin_connection(
            &persistence_state,
            &home_dir,
            &alias,
            false,
            display_name.as_deref(),
        )
    })
    .await
    .map_err(|_| ProviderError::internal())?
}

#[tauri::command]
pub async fn begin_xai_oauth_connection(
    app: tauri::AppHandle,
    persistence_state: tauri::State<'_, persistence::AppState>,
    oauth_state: tauri::State<'_, OpenAiCodexState>,
    alias: String,
    display_name: Option<String>,
) -> Result<OpenAiCodexConnectionStart, ProviderError> {
    if !alias.starts_with(XAI_OAUTH_ALIAS_PREFIX) {
        return Err(ProviderError::invalid_alias());
    }
    let home = home_dir(&app)?;
    let state = persistence_state.inner().clone();
    let manager = oauth_state.manager.clone();
    tauri::async_runtime::spawn_blocking(move || {
        manager.begin_connection(&state, &home, &alias, false, display_name.as_deref())
    })
    .await
    .map_err(|_| ProviderError::internal())?
}

#[tauri::command]
pub async fn reauthorize_provider_account(
    app: tauri::AppHandle,
    persistence_state: tauri::State<'_, persistence::AppState>,
    oauth_state: tauri::State<'_, OpenAiCodexState>,
    alias: String,
) -> Result<OpenAiCodexConnectionStart, ProviderError> {
    let home = home_dir(&app)?;
    let state = persistence_state.inner().clone();
    let manager = oauth_state.manager.clone();
    tauri::async_runtime::spawn_blocking(move || {
        manager.begin_connection(&state, &home, &alias, true, None)
    })
    .await
    .map_err(|_| ProviderError::internal())?
}

#[tauri::command]
pub async fn set_provider_enabled(
    app: tauri::AppHandle,
    persistence_state: tauri::State<'_, persistence::AppState>,
    oauth_state: tauri::State<'_, OpenAiCodexState>,
    alias: String,
    enabled: bool,
) -> Result<(), ProviderError> {
    let home = home_dir(&app)?;
    let state = persistence_state.inner().clone();
    let manager = oauth_state.manager.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = manager
            .credentials_guard
            .lock()
            .map_err(|_| ProviderError::internal())?;
        state.with_connection(&home, |connection| {
            let changed = connection
                .execute(
                    "UPDATE provider_accounts SET enabled = ?2 WHERE alias = ?1",
                    rusqlite::params![alias, enabled],
                )
                .map_err(|_| ProviderError::database())?;
            if changed != 1 {
                return Err(ProviderError::new(
                    "account_missing",
                    "A conta não está mais cadastrada.",
                ));
            }
            Ok(())
        })
    })
    .await
    .map_err(|_| ProviderError::internal())?
}

#[tauri::command]
pub async fn wait_openai_codex_connection(
    oauth_state: tauri::State<'_, OpenAiCodexState>,
    flow_id: String,
) -> Result<ProviderAccount, ProviderError> {
    let manager = oauth_state.manager.clone();
    tauri::async_runtime::spawn_blocking(move || manager.wait(&flow_id))
        .await
        .map_err(|_| ProviderError::internal())?
}

#[tauri::command]
pub async fn cancel_openai_codex_connection(
    oauth_state: tauri::State<'_, OpenAiCodexState>,
    flow_id: String,
) -> Result<(), ProviderError> {
    let manager = oauth_state.manager.clone();
    tauri::async_runtime::spawn_blocking(move || manager.cancel(&flow_id))
        .await
        .map_err(|_| ProviderError::internal())?
}

#[cfg(test)]
pub(crate) mod oauth_tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::{TcpListener, TcpStream},
        path::PathBuf,
        sync::{
            atomic::{AtomicU64, Ordering},
            Arc,
        },
        thread::JoinHandle,
        time::Duration,
    };

    #[test]
    fn model_visibility_persists_and_is_removed_with_its_account() {
        let home = test_home();
        let state = persistence::AppState::default();
        let alias = "openai-codex-visibility";
        state
            .with_connection(&home, |db| {
                persistence::insert_provider_account(db, alias, "visibility-account", None)?;
                Ok::<_, PersistenceError>(())
            })
            .expect("provider account");

        assert_eq!(
            update_provider_model_enabled(&state, &home, alias, "gpt-6-sol", false).unwrap(),
            ["gpt-6-sol"]
        );
        assert_eq!(
            update_provider_model_enabled(&state, &home, alias, "gpt-6-sol", false).unwrap(),
            ["gpt-6-sol"]
        );
        let disabled = state
            .with_connection(&home, |db| {
                persistence::list_provider_model_exclusions(db, alias)
            })
            .unwrap();
        assert_eq!(disabled, ["gpt-6-sol"]);
        assert_eq!(
            update_provider_model_enabled(&state, &home, alias, "gpt-6-sol", true).unwrap(),
            Vec::<String>::new()
        );
        assert_eq!(
            update_provider_model_enabled(&state, &home, alias, "gpt-6-sol", false).unwrap(),
            ["gpt-6-sol"]
        );

        state
            .with_connection(&home, |db| {
                db.execute("DELETE FROM provider_accounts WHERE alias = ?1", [alias])
                    .map_err(PersistenceError::from)
            })
            .unwrap();
        let orphans: i64 = state
            .with_connection(&home, |db| {
                db.query_row(
                    "SELECT COUNT(*) FROM provider_model_exclusions",
                    [],
                    |row| row.get(0),
                )
                .map_err(PersistenceError::from)
            })
            .unwrap();
        assert_eq!(orphans, 0);
        assert_eq!(
            update_provider_model_enabled(&state, &home, alias, "gpt-6-sol", false)
                .unwrap_err()
                .code,
            "account_missing"
        );
        drop(state);
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn disabled_account_is_preserved_and_rejected_before_keychain_or_network() {
        let home = test_home();
        let state = persistence::AppState::default();
        state
            .with_connection(&home, |connection| {
                let record = persistence::insert_provider_account(
                    connection,
                    "openai-codex-disabled",
                    "fixture-account",
                    None,
                )?;
                assert!(record.enabled);
                connection.execute(
                    "UPDATE provider_accounts SET enabled = 0 WHERE alias = ?1",
                    [&record.alias],
                )?;
                Ok::<_, PersistenceError>(())
            })
            .unwrap();
        let oauth = OpenAiCodexState::default();
        let err = oauth
            .credential_and_models(&state, &home, "openai-codex-disabled")
            .err()
            .unwrap();
        assert_eq!(err.code, "account_disabled");
        let records = state.list_provider_accounts(&home).unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].account_id, "fixture-account");
        assert!(!records[0].enabled);
        assert!(persistence::require_enabled_account(&state, &home, &records[0].alias).is_err());
        drop(state);
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn saved_model_choices_use_public_metadata_and_inference_still_requires_matching_auth() {
        let home = tempfile::tempdir().unwrap();
        let state = persistence::AppState::default();
        let alias = "openai-codex-offline";
        let records = state
            .with_connection(home.path(), |db| {
                persistence::insert_provider_account(db, alias, "fixture-account", None)?;
                persistence::list_provider_accounts(db)
            })
            .unwrap();
        let model: ProviderModel = serde_json::from_value(serde_json::json!({
            "id":"known-model", "name":"Known model", "reasoningLevels":["high"],
            "defaultReasoningLevel":"high", "supportsFast":true
        }))
        .unwrap();
        let account =
            ProviderAccount::from_record(records[0].clone(), None, vec![model.clone()], true);
        catalog_cache::remember(home.path(), &records, &[account]);
        let secrets = Arc::new(InMemorySecretStore::default());
        secrets.fail_load(true);
        let oauth = OpenAiCodexState {
            manager: Arc::new(OAuthManager::production(secrets.clone())),
        };
        let choice = serde_json::from_value(serde_json::json!({
            "account":alias, "model":"known-model", "reasoning":"high", "serviceTier":"priority",
            "fallback":{"executor":"claude", "account":"", "model":"sonnet", "reasoning":"low"}
        }))
        .unwrap();
        crate::agent::workflow::settings::validate_choice(&state, &oauth, home.path(), &choice)
            .unwrap();
        assert_eq!(
            oauth
                .inference_model(&state, home.path(), alias, "known-model", Some("high"))
                .err()
                .unwrap()
                .code,
            "credential_missing"
        );

        secrets.fail_load(false);
        let mut credential = CodexCredential::new(
            "synthetic",
            "synthetic-refresh",
            current_time_millis().unwrap() + 300_000,
            "different-account",
            None,
            None,
        );
        secrets.store(alias, &credential).unwrap();
        assert_eq!(
            oauth
                .inference_model(&state, home.path(), alias, "known-model", Some("high"))
                .err()
                .unwrap()
                .code,
            "account_mismatch"
        );
        credential.account_id = "fixture-account".into();
        secrets.store(alias, &credential).unwrap();
        let (_, selected) = oauth
            .inference_model(&state, home.path(), alias, "known-model", Some("high"))
            .unwrap();
        assert_eq!(selected, model);

        credential.expires = 0;
        secrets.store(alias, &credential).unwrap();
        let (url, server) = fake_token_server(
            serde_json::json!({"access_token":jwt("different-account"),"refresh_token":"rotated","expires_in":3600}).to_string(),
            "200 OK",
        );
        let oauth = OpenAiCodexState {
            manager: new_manager(url, Duration::from_secs(5), secrets.clone(), vec![]),
        };
        assert_eq!(
            oauth
                .inference_model(&state, home.path(), alias, "known-model", Some("high"))
                .err()
                .unwrap()
                .code,
            "account_mismatch"
        );
        assert_eq!(secrets.load(alias).unwrap().account_id, "fixture-account");
        server.join().unwrap();
    }

    #[test]
    fn offline_model_choices_reject_invalid_models_and_changed_account_settings() {
        use crate::agent::workflow::settings::{validate_choice, ModelChoice};

        let home = tempfile::tempdir().unwrap();
        let state = persistence::AppState::default();
        let alias = "openai-codex-choice";
        let records = state
            .with_connection(home.path(), |db| {
                persistence::insert_provider_account(db, alias, "fixture-account", None)?;
                persistence::list_provider_accounts(db)
            })
            .unwrap();
        let model = serde_json::from_value(serde_json::json!({
            "id":"known-model", "name":"Known model", "reasoningLevels":["high"],
            "defaultReasoningLevel":"high", "supportsFast":false
        }))
        .unwrap();
        let account = ProviderAccount::from_record(records[0].clone(), None, vec![model], true);
        catalog_cache::remember(home.path(), &records, &[account]);
        let oauth = OpenAiCodexState::default();
        let choice: ModelChoice = serde_json::from_value(serde_json::json!({
            "account":alias, "model":"known-model", "reasoning":"high"
        }))
        .unwrap();
        for (patch, code) in [
            (
                serde_json::json!({"model":"unknown-model"}),
                "invalid_model",
            ),
            (
                serde_json::json!({"reasoning":"unsupported"}),
                "invalid_reasoning",
            ),
            (
                serde_json::json!({"serviceTier":"priority"}),
                "invalid_service_tier",
            ),
        ] {
            let mut invalid = serde_json::to_value(&choice).unwrap();
            invalid
                .as_object_mut()
                .unwrap()
                .extend(patch.as_object().unwrap().clone());
            let invalid: ModelChoice = serde_json::from_value(invalid).unwrap();
            assert_eq!(
                serde_json::to_value(
                    validate_choice(&state, &oauth, home.path(), &invalid).unwrap_err()
                )
                .unwrap()["code"],
                code
            );
        }
        validate_choice(&state, &oauth, home.path(), &choice).unwrap();
        update_provider_model_enabled(&state, home.path(), alias, "known-model", false).unwrap();
        assert_eq!(
            serde_json::to_value(
                validate_choice(&state, &oauth, home.path(), &choice).unwrap_err()
            )
            .unwrap()["code"],
            "invalid_model"
        );
        update_provider_model_enabled(&state, home.path(), alias, "known-model", true).unwrap();
        state
            .with_connection(home.path(), |db| {
                db.execute("UPDATE provider_accounts SET enabled=0", [])
                    .map_err(PersistenceError::from)
            })
            .unwrap();
        assert_eq!(
            serde_json::to_value(
                validate_choice(&state, &oauth, home.path(), &choice).unwrap_err()
            )
            .unwrap()["code"],
            "account_disabled"
        );
        state
            .with_connection(home.path(), |db| {
                db.execute(
                    "UPDATE provider_accounts SET enabled=1,account_id='replacement'",
                    [],
                )
                .map_err(PersistenceError::from)
            })
            .unwrap();
        assert_eq!(
            serde_json::to_value(
                validate_choice(&state, &oauth, home.path(), &choice).unwrap_err()
            )
            .unwrap()["code"],
            "catalog_unavailable"
        );
    }

    static NEXT_HOME: AtomicU64 = AtomicU64::new(1);

    fn test_home() -> PathBuf {
        let id = NEXT_HOME.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "jarvis-openai-codex-oauth-{}-{id}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).expect("test home");
        path
    }

    fn free_port() -> u16 {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("free port");
        listener.local_addr().expect("free port address").port()
    }

    #[test]
    fn disconnect_waits_for_account_enrichment_and_never_recreates_removed_credentials() {
        use base64::Engine;
        use std::sync::{mpsc, Mutex};

        struct PausedLoadStore {
            inner: InMemorySecretStore,
            paused: std::sync::atomic::AtomicBool,
            loaded: mpsc::Sender<()>,
            resume: Mutex<mpsc::Receiver<()>>,
        }
        impl SecretStore for PausedLoadStore {
            fn load(&self, alias: &str) -> Result<CodexCredential, SecretStoreError> {
                let credential = self.inner.load(alias)?;
                if !self.paused.swap(true, std::sync::atomic::Ordering::SeqCst) {
                    self.loaded.send(()).expect("load notification");
                    self.resume
                        .lock()
                        .expect("resume lock")
                        .recv_timeout(Duration::from_secs(5))
                        .expect("resume load");
                }
                Ok(credential)
            }
            fn store(
                &self,
                alias: &str,
                credential: &CodexCredential,
            ) -> Result<(), SecretStoreError> {
                self.inner.store(alias, credential)
            }
            fn remove(&self, alias: &str) -> Result<(), SecretStoreError> {
                self.inner.remove(alias)
            }
        }

        let home = test_home();
        let state = persistence::AppState::default();
        let (loaded_tx, loaded_rx) = mpsc::channel();
        let (resume_tx, resume_rx) = mpsc::channel();
        let secrets = Arc::new(PausedLoadStore {
            inner: InMemorySecretStore::default(),
            paused: std::sync::atomic::AtomicBool::new(false),
            loaded: loaded_tx,
            resume: Mutex::new(resume_rx),
        });
        let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(
            serde_json::to_vec(&serde_json::json!({
                OPENAI_CODEX_PROFILE_CLAIM: { "email": "person@example.com" }
            }))
            .expect("synthetic profile"),
        );
        let credential = CodexCredential::new(
            format!("header.{payload}.signature"),
            "refresh",
            i64::MAX,
            "account-one",
            None,
            None,
        );
        let alias = "openai-codex-race";
        commit_provider_account_with_state(
            &state,
            &home,
            secrets.as_ref(),
            alias,
            &credential,
            None,
        )
        .expect("connect");
        let manager = Arc::new(OAuthManager::production(secrets.clone()));

        let list_manager = manager.clone();
        let list_state = state.clone();
        let list_home = home.clone();
        let listing =
            std::thread::spawn(move || list_manager.list_accounts(&list_state, &list_home, None));
        loaded_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("listing loaded credentials");

        let remove_manager = manager.clone();
        let remove_state = state.clone();
        let remove_home = home.clone();
        let (started_tx, started_rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel();
        let removal = std::thread::spawn(move || {
            started_tx.send(()).expect("disconnect started");
            let result = remove_manager.disconnect_account(&remove_state, &remove_home, alias);
            done_tx.send(()).expect("disconnect done");
            result
        });
        started_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("disconnect attempt");
        let disconnected_early = done_rx.recv_timeout(Duration::from_millis(100)).is_ok();
        resume_tx.send(()).expect("resume listing");
        let accounts = listing
            .join()
            .expect("listing worker")
            .expect("listing result");
        removal
            .join()
            .expect("disconnect worker")
            .expect("disconnect result");

        assert!(
            !disconnected_early,
            "disconnect must wait until credential writes complete"
        );
        assert_eq!(accounts[0].email.as_deref(), Some("person@example.com"));
        assert!(matches!(
            secrets.inner.load(alias),
            Err(SecretStoreError::Missing)
        ));
        assert!(state
            .list_provider_accounts(&home)
            .expect("remaining accounts")
            .is_empty());
        state.close();
        std::fs::remove_dir_all(home).expect("remove test home");
    }

    fn new_manager(
        token_url: String,
        timeout: Duration,
        secret_store: Arc<InMemorySecretStore>,
        callback_ports: Vec<u16>,
    ) -> Arc<OAuthManager> {
        Arc::new(OAuthManager::new(
            OAuthEndpoints::test(OPENAI_CODEX_AUTHORIZE_URL, token_url),
            callback_ports,
            timeout,
            secret_store,
        ))
    }

    fn redirect_port(start: &OpenAiCodexConnectionStart) -> u16 {
        let authorization = url::Url::parse(&start.authorization_url).expect("authorization URL");
        let redirect = authorization
            .query_pairs()
            .find(|(key, _)| key == "redirect_uri")
            .map(|(_, value)| value.into_owned())
            .expect("redirect URI");
        url::Url::parse(&redirect)
            .expect("redirect URL")
            .port()
            .expect("redirect port")
    }

    fn callback_state(start: &OpenAiCodexConnectionStart) -> String {
        url::Url::parse(&start.authorization_url)
            .expect("authorization URL")
            .query_pairs()
            .find(|(key, _)| key == "state")
            .map(|(_, value)| value.into_owned())
            .expect("callback state")
    }

    fn request(start: &OpenAiCodexConnectionStart, target: &str) -> String {
        let mut stream = TcpStream::connect(("127.0.0.1", redirect_port(start))).expect("callback");
        write!(
            stream,
            "GET {target} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"
        )
        .expect("callback request");
        let mut response = String::new();
        stream
            .read_to_string(&mut response)
            .expect("callback response");
        response
    }

    fn jwt(account_id: &str) -> String {
        use base64::Engine;
        let payload = serde_json::json!({
            OPENAI_CODEX_AUTH_CLAIM: { "chatgpt_account_id": account_id }
        });
        let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(serde_json::to_vec(&payload).expect("JWT payload"));
        format!("header.{payload}.signature")
    }

    #[test]
    fn app_credentials_require_enabled_bound_codex_identity_without_model_discovery() {
        let home = tempfile::tempdir().unwrap();
        let state = persistence::AppState::default();
        let store = Arc::new(InMemorySecretStore::default());
        let alias = "openai-codex-apps";
        let credential = CodexCredential::new(
            "app-access",
            "app-refresh",
            i64::MAX,
            "bound-account",
            None,
            None,
        );
        state
            .with_connection(home.path(), |db| {
                commit_provider_account(db, store.as_ref(), alias, &credential, None).unwrap();
                Ok::<_, PersistenceError>(())
            })
            .unwrap();
        // Invalid endpoints prove that resolving a valid credential never queries models.
        let oauth = OpenAiCodexState {
            manager: new_manager(
                "http://127.0.0.1:1/token".into(),
                Duration::from_millis(100),
                store.clone(),
                vec![],
            ),
        };
        assert_eq!(
            oauth
                .app_credential(&state, home.path(), alias)
                .unwrap()
                .access,
            "app-access"
        );
        state
            .with_connection(home.path(), |db| {
                db.execute(
                    "UPDATE provider_accounts SET enabled=0 WHERE alias=?1",
                    [alias],
                )
                .unwrap();
                Ok::<_, PersistenceError>(())
            })
            .unwrap();
        assert!(oauth.app_credential(&state, home.path(), alias).is_err());
        state
            .with_connection(home.path(), |db| {
                db.execute(
                    "UPDATE provider_accounts SET enabled=1 WHERE alias=?1",
                    [alias],
                )
                .unwrap();
                Ok::<_, PersistenceError>(())
            })
            .unwrap();
        store
            .store(
                alias,
                &CodexCredential::new(
                    "other-access",
                    "other-refresh",
                    i64::MAX,
                    "another-account",
                    None,
                    None,
                ),
            )
            .unwrap();
        assert!(oauth.app_credential(&state, home.path(), alias).is_err());
        state.close();
    }

    #[test]
    fn running_inference_renews_expired_or_rejected_tokens_without_catalog_discovery() {
        for force in [false, true] {
            let home = tempfile::tempdir().unwrap();
            let state = persistence::AppState::default();
            let store = Arc::new(InMemorySecretStore::default());
            let current = CodexCredential::new(
                "old-access",
                "old-refresh",
                if force { i64::MAX } else { 0 },
                "same-account",
                None,
                None,
            );
            state
                .with_connection(home.path(), |db| {
                    commit_provider_account(
                        db,
                        store.as_ref(),
                        "openai-codex-test",
                        &current,
                        None,
                    )
                    .unwrap();
                    Ok::<_, PersistenceError>(())
                })
                .unwrap();
            let access = jwt("same-account");
            let (url, server) = fake_token_server(serde_json::json!({"access_token":access,"refresh_token":"rotated-refresh","expires_in":3600}).to_string(), "200 OK");
            let oauth = OpenAiCodexState {
                manager: new_manager(url, Duration::from_secs(5), store.clone(), vec![]),
            };
            let next = oauth
                .renew_inference_credential(
                    &state,
                    home.path(),
                    "openai-codex-test",
                    &current,
                    force,
                )
                .unwrap();
            assert_eq!(next.access, access);
            assert!(!next.needs_refresh().unwrap());
            assert_eq!(
                store.load("openai-codex-test").unwrap().refresh,
                "rotated-refresh"
            );
            assert!(server.join().unwrap().contains("grant_type=refresh_token"));
            // A second worker still holding the old token reuses the rotation.
            let reused = oauth
                .renew_inference_credential(
                    &state,
                    home.path(),
                    "openai-codex-test",
                    &current,
                    true,
                )
                .unwrap();
            assert_eq!(reused.access, next.access);
            state.close();
        }
    }


    pub(crate) fn fake_token_server(
        response_body: String,
        status: &'static str,
    ) -> (String, JoinHandle<String>) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("fake token endpoint");
        let port = listener
            .local_addr()
            .expect("token endpoint address")
            .port();
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("token request");
            let mut request = Vec::new();
            let mut chunk = [0_u8; 1024];
            let header_end;
            loop {
                let read = stream.read(&mut chunk).expect("token request read");
                assert!(read > 0, "token request ended before headers");
                request.extend_from_slice(&chunk[..read]);
                if let Some(position) = request.windows(4).position(|window| window == b"\r\n\r\n")
                {
                    header_end = position + 4;
                    break;
                }
            }
            let headers = String::from_utf8_lossy(&request[..header_end]);
            let content_length = headers
                .lines()
                .find_map(|line| {
                    line.strip_prefix("Content-Length:")
                        .and_then(|value| value.trim().parse::<usize>().ok())
                })
                .unwrap_or(0);
            while request.len() < header_end + content_length {
                let read = stream.read(&mut chunk).expect("token body read");
                assert!(read > 0, "token request body ended early");
                request.extend_from_slice(&chunk[..read]);
            }

            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                response_body.len(),
                response_body
            );
            stream
                .write_all(response.as_bytes())
                .expect("token response");
            String::from_utf8(request).expect("token request UTF-8")
        });
        (format!("http://127.0.0.1:{port}/oauth/token"), handle)
    }

    #[test]
    fn a_permanent_refresh_rejection_requests_reauthorization_without_leaking_the_body() {
        let stored = CodexCredential::new(
            "previous-access",
            "synthetic-refresh",
            0,
            "original",
            None,
            None,
        );
        for (status, body, expected) in [
            (
                "401 Unauthorized",
                r#"{"error":{"code":"refresh_token_reused","message":"private sample"}}"#,
                "provider_reauthentication_required",
            ),
            (
                "400 Bad Request",
                r#"{"error":"invalid_grant","error_description":"private sample"}"#,
                "provider_reauthentication_required",
            ),
            (
                "503 Unavailable",
                r#"{"error":"private sample"}"#,
                "token_exchange",
            ),
        ] {
            let (url, worker) = fake_token_server(body.into(), status);
            let options = OAuthEndpoints::test(OPENAI_CODEX_AUTHORIZE_URL, url);
            let failure = refresh_credential(&options, &stored).err().unwrap();
            assert_eq!(failure.code, expected);
            assert!(!failure.message.contains("private sample"));
            assert!(worker.join().unwrap().contains("grant_type=refresh_token"));
        }
    }

    #[test]
    fn a_failed_go_catalog_refresh_leaves_other_accounts_in_the_batch() {
        let home = tempfile::tempdir().unwrap();
        let state = persistence::AppState::default();
        let manager = OAuthManager::production(Arc::new(InMemorySecretStore::default()));
        let go_alias = "opencode-go-test";
        let oauth_alias = "openai-codex-test";
        state.with_connection(home.path(), |db| {
            db.execute("INSERT INTO provider_accounts(alias,provider_kind,account_id) VALUES (?1,'opencode-go','opencode-go:test'), (?2,'openai-codex','test')", [go_alias, oauth_alias])?;
            Ok::<_, PersistenceError>(())
        }).unwrap();
        let saved = serde_json::from_value(serde_json::json!({
            "baseUrl":opencode_go::BASE_URL,"protocol":"openai-completions","authMode":"bearer","tokenField":"max_tokens",
            "models":[{"id":"test","name":"Saved model","contextWindow":6000,"maxOutputTokens":1024,
                "supportsImages":false,"supportsTools":true,"reasoning":"none","reasoningLevels":[],
                "defaultReasoningLevel":null,"thinkingBudget":null}]
        })).unwrap();
        opencode_go::remember(&state, home.path(), go_alias, &[saved]).unwrap();
        let fail = || {
            Err(ProviderError::new(
                "provider_unavailable",
                "Catálogo indisponível.",
            ))
        };
        let accounts = manager
            .refresh_models(&state, home.path(), None, fail)
            .unwrap();
        let retained = accounts
            .iter()
            .find(|account| account.alias == go_alias)
            .unwrap();
        assert!(retained.models_stale && retained.models_available);
        assert_eq!(retained.models[0].name, "Saved model");
        assert!(accounts.iter().any(|account| account.alias == oauth_alias));
        let failure = manager
            .refresh_models(&state, home.path(), Some(go_alias), fail)
            .err()
            .unwrap();
        assert_eq!(failure.code, "provider_unavailable");
        state.close();
    }

    fn redirecting_token_server(redirect_url: String) -> (String, JoinHandle<()>) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("fake token endpoint");
        let port = listener
            .local_addr()
            .expect("token endpoint address")
            .port();
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("token request");
            let response = format!(
                "HTTP/1.1 302 Found\r\nLocation: {redirect_url}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
            stream
                .write_all(response.as_bytes())
                .expect("redirect response");
        });
        (format!("http://127.0.0.1:{port}/oauth/token"), handle)
    }

    fn begin(
        manager: &Arc<OAuthManager>,
        app_state: &persistence::AppState,
        home: &std::path::Path,
        alias: &str,
    ) -> OpenAiCodexConnectionStart {
        manager
            .begin(app_state, home, alias)
            .expect("begin OAuth flow")
    }

    #[test]
    fn authorization_url_has_exact_protocol_shape_without_verifier() {
        let home = test_home();
        let app_state = persistence::AppState::default();
        let secrets = Arc::new(InMemorySecretStore::default());
        let manager = new_manager(
            "http://127.0.0.1:9/oauth/token".to_owned(),
            Duration::from_secs(1),
            secrets,
            vec![free_port()],
        );
        let start = begin(&manager, &app_state, &home, "openai-codex-url");
        let authorization = url::Url::parse(&start.authorization_url).expect("authorization URL");
        let pairs = authorization
            .query_pairs()
            .collect::<std::collections::HashMap<_, _>>();
        assert_eq!(
            authorization.origin().ascii_serialization(),
            "https://auth.openai.com"
        );
        assert_eq!(
            pairs.get("response_type").map(|value| value.as_ref()),
            Some("code")
        );
        assert_eq!(
            pairs.get("client_id").map(|value| value.as_ref()),
            Some(OPENAI_CODEX_CLIENT_ID)
        );
        assert_eq!(
            pairs.get("scope").map(|value| value.as_ref()),
            Some(OPENAI_CODEX_SCOPE)
        );
        assert_eq!(
            pairs
                .get("code_challenge_method")
                .map(|value| value.as_ref()),
            Some("S256")
        );
        assert_eq!(
            pairs
                .get("id_token_add_organizations")
                .map(|value| value.as_ref()),
            Some("true")
        );
        assert_eq!(
            pairs
                .get("codex_cli_simplified_flow")
                .map(|value| value.as_ref()),
            Some("true")
        );
        assert_eq!(
            pairs.get("originator").map(|value| value.as_ref()),
            Some("jarvis")
        );
        assert!(!start.authorization_url.contains("verifier"));
        let state = callback_state(&start);
        assert!(!state.is_empty());
        manager.cancel(&start.flow_id).expect("cancel flow");
        assert_eq!(
            manager
                .flow(&start.flow_id)
                .err()
                .expect("cancelled flow must be reaped")
                .code,
            "flow_not_found"
        );
        manager.cancel(&start.flow_id).expect("repeat cancel");
        app_state.close();
        std::fs::remove_dir_all(home).expect("remove test home");
    }

    #[test]
    fn callback_allows_only_route_and_matching_state() {
        let home = test_home();
        let app_state = persistence::AppState::default();
        let secrets = Arc::new(InMemorySecretStore::default());
        let manager = new_manager(
            "http://127.0.0.1:9/oauth/token".to_owned(),
            Duration::from_secs(1),
            secrets,
            vec![free_port()],
        );
        let start = begin(&manager, &app_state, &home, "openai-codex-callback");
        assert!(request(&start, "/unknown").starts_with("HTTP/1.1 404 Not Found"));
        let rejected = request(&start, "/auth/callback?state=wrong&code=authorization-code");
        assert!(rejected.starts_with("HTTP/1.1 400 Bad Request"));
        assert!(rejected.contains("Não foi possível autenticar"));
        assert!(rejected.contains("Retorne ao Jarvis para tentar iniciar uma nova conexão."));
        assert!(!rejected.contains("<button"));
        assert!(!rejected.contains("<script"));
        assert!(!rejected.contains("authorization-code"));
        assert_eq!(
            manager.wait(&start.flow_id).expect_err("state result").code,
            "callback_state"
        );
        let accounts = app_state
            .list_provider_accounts(&home)
            .expect("account list");
        assert!(accounts.is_empty());
        app_state.close();
        std::fs::remove_dir_all(home).expect("remove test home");
    }

    #[test]
    fn token_exchange_does_not_follow_redirects() {
        let target_listener = TcpListener::bind(("127.0.0.1", 0)).expect("redirect target");
        let target_port = target_listener
            .local_addr()
            .expect("redirect target address")
            .port();
        let target_handle = std::thread::spawn(move || {
            target_listener
                .set_nonblocking(true)
                .expect("redirect target nonblocking");
            let deadline = std::time::Instant::now() + Duration::from_millis(500);
            loop {
                match target_listener.accept() {
                    Ok(_) => return true,
                    Err(error)
                        if error.kind() == std::io::ErrorKind::WouldBlock
                            && std::time::Instant::now() < deadline =>
                    {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => return false,
                }
            }
        });

        let (token_url, token_server) =
            redirecting_token_server(format!("http://127.0.0.1:{target_port}/oauth/token"));
        let endpoints = OAuthEndpoints::test(OPENAI_CODEX_AUTHORIZE_URL, token_url);
        let error = exchange_authorization_code(
            &endpoints,
            "AUTHORIZATION_CODE",
            "PKCE_VERIFIER",
            "http://localhost:1455/auth/callback",
        )
        .err()
        .expect("redirect response must fail token exchange");

        assert_eq!(error.code, "token_exchange");
        token_server.join().expect("token server");
        assert!(
            !target_handle.join().expect("redirect target"),
            "token request followed an unsafe redirect"
        );
    }

    #[test]
    fn reauthorization_keeps_old_credentials_until_success_and_survives_cancellation() {
        let home = test_home();
        let state = persistence::AppState::default();
        let secrets = Arc::new(InMemorySecretStore::default());
        let alias = "openai-codex-reauthorize";
        let old = CodexCredential::new(
            "old-access",
            "old-refresh",
            i64::MAX,
            "existing-account",
            None,
            Some("plus".into()),
        );
        commit_provider_account_with_state(&state, &home, secrets.as_ref(), alias, &old, None)
            .unwrap();
        let original = state.list_provider_accounts(&home).unwrap();
        let access = jwt("existing-account");
        let (token_url, server) = fake_token_server(
            serde_json::json!({
                "access_token": access, "refresh_token": "new-refresh", "expires_in": 3600
            })
            .to_string(),
            "200 OK",
        );
        let manager = new_manager(
            token_url,
            Duration::from_secs(5),
            secrets.clone(),
            vec![free_port()],
        );
        assert_eq!(
            manager.begin(&state, &home, alias).unwrap_err().code,
            "duplicate_account"
        );
        let cancelled = manager
            .begin_connection(&state, &home, alias, true, None)
            .unwrap();
        let pending = manager.flow(&cancelled.flow_id).unwrap();
        manager.cancel(&cancelled.flow_id).unwrap();
        assert_eq!(pending.wait().unwrap_err().code, "cancelled");
        assert_eq!(secrets.load(alias).unwrap().access, "old-access");
        assert_eq!(state.list_provider_accounts(&home).unwrap(), original);

        // Use a fresh ephemeral callback port; cancellation may still be releasing the first listener.
        let manager = new_manager(
            manager.endpoints.token_url.clone(),
            Duration::from_secs(5),
            secrets.clone(),
            vec![free_port()],
        );
        let start = manager
            .begin_connection(&state, &home, alias, true, None)
            .unwrap();
        assert_eq!(secrets.load(alias).unwrap().refresh, "old-refresh");
        request(
            &start,
            &format!(
                "/auth/callback?state={}&code=AUTHORIZATION_CODE",
                callback_state(&start)
            ),
        );
        assert_eq!(manager.wait(&start.flow_id).unwrap().alias, alias);
        server.join().unwrap();
        assert_eq!(state.list_provider_accounts(&home).unwrap(), original);
        let renewed = secrets.load(alias).unwrap();
        assert_eq!(renewed.access, access);
        assert_eq!(renewed.refresh, "new-refresh");
        state.close();
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn reauthorization_token_failure_preserves_existing_account() {
        let home = test_home();
        let state = persistence::AppState::default();
        let secrets = Arc::new(InMemorySecretStore::default());
        let alias = "openai-codex-reauthorize";
        let old = CodexCredential::new(
            "old-access",
            "old-refresh",
            i64::MAX,
            "existing-account",
            None,
            None,
        );
        commit_provider_account_with_state(&state, &home, secrets.as_ref(), alias, &old, None)
            .unwrap();
        let original = state.list_provider_accounts(&home).unwrap();
        let (token_url, server) = fake_token_server("{}".into(), "400 Bad Request");
        let manager = new_manager(
            token_url,
            Duration::from_secs(5),
            secrets.clone(),
            vec![free_port()],
        );
        let start = manager
            .begin_connection(&state, &home, alias, true, None)
            .unwrap();
        request(
            &start,
            &format!(
                "/auth/callback?state={}&code=AUTHORIZATION_CODE",
                callback_state(&start)
            ),
        );
        assert_eq!(
            manager.wait(&start.flow_id).unwrap_err().code,
            "token_exchange"
        );
        server.join().unwrap();
        assert_eq!(state.list_provider_accounts(&home).unwrap(), original);
        assert_eq!(secrets.load(alias).unwrap().access, "old-access");
        state.close();
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn fake_issuer_success_commits_metadata_and_secret_without_redaction_leaks() {
        let access = jwt("account-success");
        let refresh = "REFRESH_SECRET";
        let (token_url, token_server) = fake_token_server(
            serde_json::json!({
                "access_token": access,
                "refresh_token": refresh,
                "expires_in": 3600
            })
            .to_string(),
            "200 OK",
        );
        let home = test_home();
        let app_state = persistence::AppState::default();
        let secrets = Arc::new(InMemorySecretStore::default());
        let manager = new_manager(
            token_url,
            Duration::from_secs(2),
            secrets.clone(),
            vec![free_port()],
        );
        let start = begin(&manager, &app_state, &home, "openai-codex-success");
        let state = callback_state(&start);
        let callback_response = request(
            &start,
            &format!("/auth/callback?state={state}&code=AUTHORIZATION_CODE"),
        );
        assert!(callback_response.starts_with("HTTP/1.1 200 OK"));
        assert!(callback_response.contains("Jarvis — Autenticação"));
        assert!(callback_response.contains("Autenticação recebida"));
        assert!(callback_response.contains("Você pode fechar esta aba"));
        assert!(!callback_response.contains("<button"));
        assert!(!callback_response.contains("<script"));
        // The page must carry the current brand mark and drop the stale chevron.
        assert!(callback_response.contains("data:image/png;base64,"));
        assert!(!callback_response.contains("jarvisChevron"));
        let account = manager.wait(&start.flow_id).expect("OAuth success");
        let token_request = token_server.join().expect("token server");
        assert!(token_request.contains("grant_type=authorization_code"));
        assert!(token_request.contains(&format!("client_id={OPENAI_CODEX_CLIENT_ID}")));
        assert!(token_request.contains("code=AUTHORIZATION_CODE"));
        assert!(token_request.contains("code_verifier="));
        assert!(token_request.contains("redirect_uri=http%3A%2F%2Flocalhost%3A"));

        let records = app_state
            .list_provider_accounts(&home)
            .expect("account list");
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].account_id, "account-success");
        let credential = secrets.load("openai-codex-success").expect("credential");
        assert_eq!(credential.access, access);
        assert_eq!(credential.refresh, refresh);
        assert_eq!(credential.account_id, "account-success");
        let serialized = serde_json::to_string(&account).expect("account JSON");
        assert!(!serialized.contains("REFRESH_SECRET"));
        assert!(!serialized.contains("AUTHORIZATION_CODE"));
        assert!(!serialized.contains(&state));
        assert!(serde_json::to_string(&ProviderError::new(
            "malformed_token",
            "A resposta de autenticação é inválida.",
        ))
        .expect("error JSON")
        .find("REFRESH_SECRET")
        .is_none());
        app_state.close();
        std::fs::remove_dir_all(home).expect("remove test home");
    }

    #[test]
    fn cancel_during_commit_returns_durable_success() {
        let access = jwt("account-cancel-race");
        let (token_url, token_server) = fake_token_server(
            serde_json::json!({
                "access_token": access,
                "refresh_token": "REFRESH_SECRET",
                "expires_in": 3600
            })
            .to_string(),
            "200 OK",
        );
        let home = test_home();
        let app_state = persistence::AppState::default();
        let secrets = Arc::new(InMemorySecretStore::default());
        let entries = secrets.entries.lock().expect("secret store gate");
        let manager = new_manager(
            token_url,
            Duration::from_secs(2),
            secrets.clone(),
            vec![free_port()],
        );
        let start = begin(&manager, &app_state, &home, "openai-codex-cancel-race");
        request(
            &start,
            &format!(
                "/auth/callback?state={}&code=AUTHORIZATION_CODE",
                callback_state(&start)
            ),
        );
        token_server.join().expect("token server");
        let flow = manager.flow(&start.flow_id).expect("active flow");
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        loop {
            match flow.commit_guard.try_lock() {
                Ok(guard) => drop(guard),
                Err(std::sync::TryLockError::WouldBlock) => break,
                Err(std::sync::TryLockError::Poisoned(_)) => panic!("commit guard poisoned"),
            }
            assert!(std::time::Instant::now() < deadline, "commit did not start");
            std::thread::yield_now();
        }

        let manager_for_wait = manager.clone();
        let flow_id = start.flow_id.clone();
        let wait = std::thread::spawn(move || manager_for_wait.wait(&flow_id));
        while !flow.wait_started.load(std::sync::atomic::Ordering::Acquire) {
            assert!(std::time::Instant::now() < deadline, "wait did not start");
            std::thread::yield_now();
        }
        let manager_for_cancel = manager.clone();
        let flow_id = start.flow_id.clone();
        let cancel = std::thread::spawn(move || manager_for_cancel.cancel(&flow_id));
        let cancel_deadline = std::time::Instant::now() + Duration::from_secs(2);
        while !flow.cancelled.load(std::sync::atomic::Ordering::Acquire) {
            assert!(
                std::time::Instant::now() < cancel_deadline,
                "cancel did not start"
            );
            std::thread::yield_now();
        }
        drop(entries);

        let account = wait.join().expect("wait thread").expect("durable success");
        cancel.join().expect("cancel thread").expect("cancel flow");
        assert_eq!(account.alias, "openai-codex-cancel-race");
        assert_eq!(
            app_state
                .list_provider_accounts(&home)
                .expect("account list")
                .len(),
            1
        );
        assert!(secrets.load("openai-codex-cancel-race").is_ok());
        app_state.close();
        std::fs::remove_dir_all(home).expect("remove test home");
    }

    #[test]
    fn denial_timeout_cancellation_and_one_active_flow_never_create_accounts() {
        let home = test_home();
        let app_state = persistence::AppState::default();
        let secrets = Arc::new(InMemorySecretStore::default());
        let manager = new_manager(
            "http://127.0.0.1:9/oauth/token".to_owned(),
            Duration::from_secs(5),
            secrets.clone(),
            vec![free_port(), free_port(), free_port()],
        );
        let first = begin(&manager, &app_state, &home, "openai-codex-first");
        let second = manager
            .begin(&app_state, &home, "openai-codex-second")
            .expect_err("one active flow");
        assert_eq!(second.code, "active_flow");
        let flow = manager.flow(&first.flow_id).expect("active flow");
        let manager_for_wait = manager.clone();
        let flow_id = first.flow_id.clone();
        let wait = std::thread::spawn(move || manager_for_wait.wait(&flow_id));
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while !flow.wait_started.load(std::sync::atomic::Ordering::Acquire) {
            assert!(std::time::Instant::now() < deadline, "wait did not start");
            std::thread::yield_now();
        }
        manager.cancel(&first.flow_id).expect("cancel flow");
        assert_eq!(
            wait.join()
                .expect("wait thread")
                .expect_err("cancel result")
                .code,
            "cancelled"
        );
        assert!(manager.flow(&first.flow_id).is_err());

        // Only the expiry scenario should race a short deadline. Cancellation and
        // denial must test their outcomes even on a loaded CI runner.
        let timeout_manager = new_manager(
            "http://127.0.0.1:9/oauth/token".to_owned(),
            Duration::from_millis(60),
            secrets,
            vec![free_port()],
        );
        let timeout_flow = begin(&timeout_manager, &app_state, &home, "openai-codex-timeout");
        let timeout_error = timeout_manager
            .wait(&timeout_flow.flow_id)
            .expect_err("timeout result");
        assert_eq!(timeout_error.code, "timeout");
        timeout_manager
            .cancel(&timeout_flow.flow_id)
            .expect("cancel settled flow");
        timeout_manager
            .cancel(&timeout_flow.flow_id)
            .expect("repeat cancel settled flow");
        let denial_flow = begin(&manager, &app_state, &home, "openai-codex-denial");
        let response = request(
            &denial_flow,
            &format!(
                "/auth/callback?state={}&error=access_denied",
                callback_state(&denial_flow)
            ),
        );
        assert!(response.starts_with("HTTP/1.1 400 Bad Request"));
        assert_eq!(
            manager
                .wait(&denial_flow.flow_id)
                .expect_err("denial result")
                .code,
            "denied"
        );
        assert!(app_state
            .list_provider_accounts(&home)
            .expect("account list")
            .is_empty());
        app_state.close();
        std::fs::remove_dir_all(home).expect("remove test home");
    }

    #[test]
    fn malformed_tokens_and_secret_failures_leave_no_metadata() {
        let (token_url, token_server) = fake_token_server(
            r#"{"access_token":"","refresh_token":"REFRESH_SECRET","expires_in":3600}"#.to_owned(),
            "200 OK",
        );
        let home = test_home();
        let app_state = persistence::AppState::default();
        let secrets = Arc::new(InMemorySecretStore::default());
        let manager = new_manager(
            token_url,
            Duration::from_secs(2),
            secrets.clone(),
            vec![free_port()],
        );
        let malformed = begin(&manager, &app_state, &home, "openai-codex-malformed");
        request(
            &malformed,
            &format!(
                "/auth/callback?state={}&code=code",
                callback_state(&malformed)
            ),
        );
        let error = manager
            .wait(&malformed.flow_id)
            .expect_err("malformed token");
        token_server.join().expect("token server");
        assert_eq!(error.code, "malformed_token");
        assert!(!error.message.contains("REFRESH_SECRET"));
        assert!(app_state
            .list_provider_accounts(&home)
            .expect("account list")
            .is_empty());

        let access = jwt("account-secret-failure");
        let (token_url, token_server) = fake_token_server(
            serde_json::json!({
                "access_token": access,
                "refresh_token": "REFRESH_SECRET",
                "expires_in": 3600
            })
            .to_string(),
            "200 OK",
        );
        secrets.fail_store(true);
        let manager = new_manager(
            token_url,
            Duration::from_secs(2),
            secrets,
            vec![free_port()],
        );
        let failed = begin(&manager, &app_state, &home, "openai-codex-secret-failure");
        request(
            &failed,
            &format!("/auth/callback?state={}&code=code", callback_state(&failed)),
        );
        assert_eq!(
            manager
                .wait(&failed.flow_id)
                .expect_err("secret store failure")
                .code,
            "secret_store"
        );
        token_server.join().expect("token server");
        assert!(app_state
            .list_provider_accounts(&home)
            .expect("account list")
            .is_empty());
        app_state.close();
        std::fs::remove_dir_all(home).expect("remove test home");
    }

    #[test]
    fn duplicate_account_port_conflict_and_disconnect_are_safe() {
        let access = jwt("account-duplicate");
        let (token_url, token_server) = fake_token_server(
            serde_json::json!({
                "access_token": access,
                "refresh_token": "REFRESH_ONE",
                "expires_in": 3600
            })
            .to_string(),
            "200 OK",
        );
        let home = test_home();
        let app_state = persistence::AppState::default();
        let secrets = Arc::new(InMemorySecretStore::default());
        let manager = new_manager(
            token_url,
            Duration::from_secs(2),
            secrets.clone(),
            vec![free_port()],
        );
        let first = begin(&manager, &app_state, &home, "openai-codex-duplicate-one");
        request(
            &first,
            &format!("/auth/callback?state={}&code=code", callback_state(&first)),
        );
        manager.wait(&first.flow_id).expect("first account");
        token_server.join().expect("token server");

        let access = jwt("account-duplicate");
        let (token_url, token_server) = fake_token_server(
            serde_json::json!({
                "access_token": access,
                "refresh_token": "REFRESH_TWO",
                "expires_in": 3600
            })
            .to_string(),
            "200 OK",
        );
        let manager = new_manager(
            token_url,
            Duration::from_secs(2),
            secrets.clone(),
            vec![free_port()],
        );
        let duplicate = begin(&manager, &app_state, &home, "openai-codex-duplicate-two");
        request(
            &duplicate,
            &format!(
                "/auth/callback?state={}&code=code",
                callback_state(&duplicate)
            ),
        );
        assert_eq!(
            manager
                .wait(&duplicate.flow_id)
                .expect_err("duplicate account")
                .code,
            "duplicate_account"
        );
        token_server.join().expect("token server");
        assert!(matches!(
            secrets.load("openai-codex-duplicate-two"),
            Err(SecretStoreError::Missing)
        ));

        let port_one = free_port();
        let port_two = free_port();
        let listener_one = TcpListener::bind(("127.0.0.1", port_one)).expect("port one");
        let listener_two = TcpListener::bind(("127.0.0.1", port_two)).expect("port two");
        let blocked_manager = new_manager(
            "http://127.0.0.1:9/oauth/token".to_owned(),
            Duration::from_secs(1),
            secrets.clone(),
            vec![port_one, port_two],
        );
        let error = blocked_manager
            .begin(&app_state, &home, "openai-codex-blocked")
            .expect_err("port conflict");
        assert_eq!(error.code, "port_unavailable");
        drop(listener_one);
        drop(listener_two);

        disconnect_provider_account_with_state(
            &app_state,
            &home,
            secrets.as_ref(),
            "openai-codex-duplicate-one",
        )
        .expect("disconnect");
        assert!(secrets.load("openai-codex-duplicate-one").is_err());
        assert!(app_state
            .list_provider_accounts(&home)
            .expect("account list")
            .is_empty());
        disconnect_provider_account_with_state(
            &app_state,
            &home,
            secrets.as_ref(),
            "openai-codex-duplicate-one",
        )
        .expect("idempotent disconnect");
        app_state.close();
        std::fs::remove_dir_all(home).expect("remove test home");
    }
}
