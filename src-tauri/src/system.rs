//! Native preferences and OS services, independent of the visible conversation.
mod notifications;
#[cfg(test)]
mod tests;
pub(crate) mod unread;

use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet, VecDeque},
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{mpsc, Mutex, OnceLock},
    time::Duration,
};
use tauri::{Emitter, Manager};

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SleepMode {
    #[default]
    Off,
    Active,
    Open,
}
impl SleepMode {
    fn inhibit(self, active: bool) -> bool {
        self == Self::Open || self == Self::Active && active
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub(crate) enum ResponseLanguage {
    #[default]
    #[serde(rename = "pt-BR")]
    PortugueseBrazil,
    #[serde(rename = "en")]
    English,
    #[serde(rename = "es")]
    Spanish,
    #[serde(rename = "fr")]
    French,
    #[serde(rename = "de")]
    German,
    #[serde(rename = "it")]
    Italian,
    #[serde(rename = "ja")]
    Japanese,
    #[serde(rename = "zh-CN")]
    ChineseSimplified,
}

impl ResponseLanguage {
    pub(crate) fn prompt_instruction(self) -> &'static str {
        match self {
            Self::PortugueseBrazil => "Use Brazilian Portuguese (pt-BR) for user-facing prose unless the user explicitly requests another language.",
            Self::English => "Use English for user-facing prose unless the user explicitly requests another language.",
            Self::Spanish => "Use Spanish for user-facing prose unless the user explicitly requests another language.",
            Self::French => "Use French for user-facing prose unless the user explicitly requests another language.",
            Self::German => "Use German for user-facing prose unless the user explicitly requests another language.",
            Self::Italian => "Use Italian for user-facing prose unless the user explicitly requests another language.",
            Self::Japanese => "Use Japanese for user-facing prose unless the user explicitly requests another language.",
            Self::ChineseSimplified => "Use Simplified Chinese for user-facing prose unless the user explicitly requests another language.",
        }
    }
}

pub(crate) const DEFAULT_ASK_USER_TIMEOUT_SECONDS: u16 = 30;
const DEFAULT_ACCENT_COLOR: &str = "#c5de78";
const BUNDLED_TERMINAL_FONT: &str = "JetBrains Mono";
const TERMINAL_FONT_PRIORITY: &[&str] = &[
    "MesloLGS NF",
    "MesloLGS Nerd Font Mono",
    "NotoSansM Nerd Font Mono",
    "NotoMono Nerd Font Mono",
    "JetBrainsMono Nerd Font",
    "CaskaydiaCove Nerd Font Mono",
    "Hack Nerd Font Mono",
    "FiraCode Nerd Font",
    BUNDLED_TERMINAL_FONT,
];

fn order_terminal_fonts(fonts: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut unique = BTreeMap::new();
    for font in fonts
        .into_iter()
        .chain(std::iter::once(BUNDLED_TERMINAL_FONT.to_string()))
    {
        let font = font.trim();
        if font.is_empty() || font.len() > 160 || font.chars().any(char::is_control) {
            continue;
        }
        unique
            .entry(font.to_lowercase())
            .or_insert_with(|| font.to_string());
    }
    let mut fonts: Vec<_> = unique.into_values().collect();
    fonts.sort_by(|left, right| {
        let rank = |font: &str| {
            TERMINAL_FONT_PRIORITY
                .iter()
                .position(|candidate| candidate.eq_ignore_ascii_case(font))
                .unwrap_or_else(|| {
                    TERMINAL_FONT_PRIORITY.len()
                        + usize::from(!font.to_lowercase().contains("nerd font"))
                })
        };
        rank(left)
            .cmp(&rank(right))
            .then_with(|| left.to_lowercase().cmp(&right.to_lowercase()))
    });
    fonts.truncate(256);
    fonts
}

fn available_terminal_fonts() -> &'static [String] {
    static FONTS: OnceLock<Vec<String>> = OnceLock::new();
    FONTS.get_or_init(|| {
        let mut database = fontdb::Database::new();
        database.load_system_fonts();
        order_terminal_fonts(
            database
                .faces()
                .filter(|face| face.monospaced)
                .filter_map(|face| face.families.first().map(|(family, _)| family.clone())),
        )
    })
}

fn terminal_font_error(font: Option<&str>, fonts: &[String]) -> Option<String> {
    font.filter(|font| {
        !fonts
            .iter()
            .any(|available| available.eq_ignore_ascii_case(font))
    })
    .map(|font| {
        format!(
            "A fonte '{font}' não foi encontrada no sistema. Instale-a ou escolha uma das fontes detectadas."
        )
    })
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub(crate) struct TerminalPreferences {
    /// `None` follows the account login shell. A configured value is passed
    /// directly to the PTY and is never interpreted by another shell.
    pub shell: Option<String>,
    /// Empty uses conservative shell-specific interactive/login defaults.
    pub arguments: Vec<String>,
    /// `None` lets the UI prefer installed Nerd Fonts before its bundled mono font.
    pub font_family: Option<String>,
    pub font_size: u16,
}

impl Default for TerminalPreferences {
    fn default() -> Self {
        Self {
            shell: None,
            arguments: Vec::new(),
            font_family: None,
            font_size: 13,
        }
    }
}

impl TerminalPreferences {
    fn validate(&self) -> Result<(), String> {
        if self.shell.as_ref().is_some_and(|shell| {
            let shell = shell.trim();
            shell.is_empty() || shell.len() > 4096 || shell.contains('\0')
        }) {
            return Err("Informe um executável de shell válido.".into());
        }
        if self.arguments.len() > 16
            || self.arguments.iter().any(|argument| {
                argument.is_empty() || argument.len() > 512 || argument.contains('\0')
            })
        {
            return Err("Use até 16 argumentos de shell válidos, um por linha.".into());
        }
        if self.font_family.as_ref().is_some_and(|font| {
            let font = font.trim();
            font.is_empty() || font.len() > 160 || font.chars().any(char::is_control)
        }) {
            return Err("Informe uma família de fonte válida.".into());
        }
        if !(9..=32).contains(&self.font_size) {
            return Err("O tamanho da fonte deve ficar entre 9 e 32 pixels.".into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CloseBehavior {
    #[default]
    Tray,
    Exit,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum OperationMode {
    Supervised,
    #[default]
    Yolo,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ChatSendMode {
    #[default]
    Queued,
    Instant,
}

impl ChatSendMode {
    fn is_queued(&self) -> bool {
        *self == Self::Queued
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct Preferences {
    pub(crate) operation_mode: OperationMode,
    #[serde(skip_serializing_if = "ChatSendMode::is_queued")]
    pub(crate) chat_send_mode: ChatSendMode,
    pub(crate) accent_color: String,
    pub(crate) user_display_name: String,
    pub prevent_sleep: SleepMode,
    pub(crate) close_behavior: CloseBehavior,
    pub notifications: bool,
    pub companion_enabled: bool,
    pub ask_user_timeout_seconds: u16,
    pub(crate) response_language: ResponseLanguage,
    pub(crate) terminal: TerminalPreferences,
    pub(crate) claude: crate::claude::ProviderPreferences,
    pub(crate) muse: crate::claude::ProviderPreferences,
    // Old system files may contain the retired CLI settings. Consume them without
    // exposing a provider or carrying its configuration into future saves.
    #[serde(
        default,
        skip_serializing,
        rename = "agy",
        deserialize_with = "discard_retired_cli_preferences"
    )]
    pub(crate) _retired_cli_preferences: (),
    pub(crate) browser: crate::agent::browser::BrowserPreferences,
    pub(crate) computer_use_mode: crate::agent::computer::ComputerMode,
    pub(crate) chat_title_model: Option<crate::agent::workflow::settings::ModelChoice>,
    pub(crate) prompt_refinement_model: Option<crate::agent::workflow::settings::ModelChoice>,
    pub(crate) message_predictions_enabled: bool,
    pub(crate) message_prediction_model: Option<crate::agent::workflow::settings::ModelChoice>,
}

fn discard_retired_cli_preferences<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<(), D::Error> {
    serde::de::IgnoredAny::deserialize(deserializer).map(|_| ())
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            operation_mode: OperationMode::default(),
            chat_send_mode: ChatSendMode::default(),
            accent_color: DEFAULT_ACCENT_COLOR.into(),
            user_display_name: String::new(),
            prevent_sleep: SleepMode::Off,
            close_behavior: CloseBehavior::default(),
            notifications: false,
            companion_enabled: false,
            ask_user_timeout_seconds: DEFAULT_ASK_USER_TIMEOUT_SECONDS,
            response_language: ResponseLanguage::default(),
            terminal: TerminalPreferences::default(),
            claude: crate::claude::ProviderPreferences::default(),
            muse: crate::claude::ProviderPreferences::default(),
            _retired_cli_preferences: (),
            browser: crate::agent::browser::BrowserPreferences::default(),
            computer_use_mode: crate::agent::computer::ComputerMode::default(),
            chat_title_model: None,
            prompt_refinement_model: None,
            message_predictions_enabled: true,
            message_prediction_model: None,
        }
    }
}

impl Preferences {
    fn remove_retired_provider_choices(&mut self) {
        for model in [
            &mut self.chat_title_model,
            &mut self.prompt_refinement_model,
            &mut self.message_prediction_model,
        ] {
            if model.as_ref().is_some_and(|choice| choice.account.starts_with("antigravity-")) {
                *model = None;
            }
        }
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        if self.user_display_name.chars().count() > 60 || self.user_display_name.chars().any(char::is_control) {
            return Err("Informe um nome de até 60 caracteres, sem quebras de linha.".into());
        }
        if !valid_accent_color(&self.accent_color) {
            return Err("Informe uma cor de destaque no formato #RRGGBB.".into());
        }
        if !(1..=3600).contains(&self.ask_user_timeout_seconds) {
            return Err("O tempo das perguntas deve ficar entre 1 e 3.600 segundos.".into());
        }
        self.terminal.validate()?;
        self.claude.validate()?;
        validate_muse_preferences(&self.muse)?;
        if let Some(choice) = &self.chat_title_model {
            validate_chat_title_model(choice)?;
        }
        if let Some(choice) = &self.prompt_refinement_model {
            validate_prompt_refinement_model(choice)?;
        }
        if let Some(choice) = &self.message_prediction_model {
            validate_message_prediction_model(choice)?;
        }
        Ok(())
    }
}

fn valid_accent_color(value: &str) -> bool {
    value
        .strip_prefix('#')
        .is_some_and(|hex| hex.len() == 6 && hex.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

pub(crate) const CHAT_TITLE_MODEL_KEY: &str = "chat_title";
pub(crate) const PROMPT_REFINEMENT_MODEL_KEY: &str = "prompt_refinement";
pub(crate) const MESSAGE_PREDICTION_MODEL_KEY: &str = "message_prediction";

pub(crate) fn validate_message_prediction_model(
    choice: &crate::agent::workflow::settings::ModelChoice,
) -> Result<(), String> {
    choice
        .validate_shape()
        .map_err(|error| error.message().to_owned())?;
    if choice.executor != crate::claude::Executor::Jarvis || choice.fallback.is_some() {
        return Err("Para prever mensagens, escolha um provedor do Mutira e um único modelo.".into());
    }
    Ok(())
}

pub(crate) fn resolved_message_prediction_model(
    db: &rusqlite::Connection,
    preferences: &Preferences,
) -> Result<
    Option<crate::agent::workflow::settings::ModelChoice>,
    crate::persistence::PersistenceError,
> {
    preferences
        .message_prediction_model
        .as_ref()
        .map(|choice| crate::model_bindings::resolve(db, MESSAGE_PREDICTION_MODEL_KEY, choice))
        .transpose()
}

pub(crate) fn validate_prompt_refinement_model(
    choice: &crate::agent::workflow::settings::ModelChoice,
) -> Result<(), String> {
    choice
        .validate_shape()
        .map_err(|error| error.message().to_owned())?;
    if choice.executor != crate::claude::Executor::Jarvis || choice.fallback.is_some() {
        return Err("Para refinar prompts, escolha um provedor do Mutira e um único modelo.".into());
    }
    Ok(())
}

pub(crate) fn resolved_prompt_refinement_model(
    db: &rusqlite::Connection,
    preferences: &Preferences,
) -> Result<
    Option<crate::agent::workflow::settings::ModelChoice>,
    crate::persistence::PersistenceError,
> {
    preferences
        .prompt_refinement_model
        .as_ref()
        .map(|choice| crate::model_bindings::resolve(db, PROMPT_REFINEMENT_MODEL_KEY, choice))
        .transpose()
}

pub(crate) fn validate_chat_title_model(
    choice: &crate::agent::workflow::settings::ModelChoice,
) -> Result<(), String> {
    choice
        .validate_shape()
        .map_err(|error| error.message().to_owned())?;
    if choice.executor != crate::claude::Executor::Jarvis || choice.fallback.is_some() {
        return Err("Para os títulos, escolha um provedor do Mutira e um único modelo.".into());
    }
    Ok(())
}

pub(crate) fn resolved_chat_title_model(
    db: &rusqlite::Connection,
    preferences: &Preferences,
) -> Result<
    Option<crate::agent::workflow::settings::ModelChoice>,
    crate::persistence::PersistenceError,
> {
    preferences
        .chat_title_model
        .as_ref()
        .map(|choice| crate::model_bindings::resolve(db, CHAT_TITLE_MODEL_KEY, choice))
        .transpose()
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    preferences: Preferences,
    sleep_inhibited: bool,
    sleep_error: Option<String>,
    notification_error: Option<String>,
    available_terminal_shells: Vec<String>,
    available_terminal_fonts: Vec<String>,
    resolved_terminal_shell: Option<String>,
    terminal_error: Option<String>,
    terminal_font_error: Option<String>,
    companion_supported: bool,
    tray_supported: bool,
    companion_error: Option<String>,
}

struct Store {
    path: PathBuf,
    preferences: Preferences,
}
impl Store {
    fn open(path: PathBuf) -> Result<Self, String> {
        let mut preferences: Preferences = match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|_| "Não foi possível ler as preferências do sistema.".to_string())?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Preferences::default(),
            Err(_) => return Err("Não foi possível abrir as preferências do sistema.".into()),
        };
        preferences.remove_retired_provider_choices();
        preferences.validate()?;
        Ok(Self { path, preferences })
    }
    fn save(&mut self, preferences: Preferences) -> Result<(), String> {
        preferences.validate()?;
        let persist = || -> Result<(), Box<dyn std::error::Error>> {
            let parent = self.path.parent().ok_or("Missing preferences directory")?;
            fs::create_dir_all(parent)?;
            let mut file = tempfile::NamedTempFile::new_in(parent)?;
            file.write_all(&serde_json::to_vec_pretty(&preferences)?)?;
            file.as_file().sync_all()?;
            file.persist(&self.path)?;
            Ok(())
        };
        persist().map_err(|_| "Não foi possível salvar as preferências do sistema.".to_string())?;
        self.preferences = preferences;
        Ok(())
    }
}

pub(crate) fn ask_user_timeout_seconds(home: &Path) -> u16 {
    Store::open(crate::data_dir::root(home).join("system.json"))
        .map(|store| store.preferences.ask_user_timeout_seconds)
        .unwrap_or(DEFAULT_ASK_USER_TIMEOUT_SECONDS)
}

pub(crate) fn response_language(home: &Path) -> ResponseLanguage {
    Store::open(crate::data_dir::root(home).join("system.json"))
        .map(|store| store.preferences.response_language)
        .unwrap_or_default()
}

pub(crate) fn user_display_name(home: &Path) -> String {
    Store::open(crate::data_dir::root(home).join("system.json"))
        .ok()
        .map(|store| store.preferences.user_display_name.trim().to_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "Você".into())
}

#[derive(Default)]
struct Recent {
    keys: HashSet<String>,
    order: VecDeque<String>,
}
impl Recent {
    fn insert(&mut self, key: String) -> bool {
        if !self.keys.insert(key.clone()) {
            return false;
        }
        self.order.push_back(key);
        if self.order.len() > 512 {
            if let Some(old) = self.order.pop_front() {
                self.keys.remove(&old);
            }
        }
        true
    }
}

struct Power<T> {
    lease: Option<T>,
    error: Option<String>,
    retry: std::time::Instant,
}
impl<T> Default for Power<T> {
    fn default() -> Self {
        Self {
            lease: None,
            error: None,
            retry: std::time::Instant::now(),
        }
    }
}
impl<T> Power<T> {
    fn reconcile(
        &mut self,
        desired: bool,
        now: std::time::Instant,
        acquire: impl FnOnce() -> Result<T, String>,
    ) {
        if !desired {
            self.lease = None;
            self.error = None;
            self.retry = now;
        } else if self.lease.is_none() && now >= self.retry {
            match acquire() {
                Ok(lease) => {
                    self.lease = Some(lease);
                    self.error = None;
                }
                Err(error) => {
                    self.error = Some(error);
                    self.retry = now + Duration::from_secs(30);
                }
            }
        }
    }
    fn status(&self) -> (bool, Option<String>) {
        (self.lease.is_some(), self.error.clone())
    }
}

#[derive(Default)]
pub struct SystemState {
    unread: unread::UnreadState,
    store: Mutex<Option<Result<Store, String>>>,
    sleep: Mutex<(bool, Option<String>)>,
    notification_error: Mutex<Option<String>>,
    recent: Mutex<Recent>,
    worker: Mutex<Option<(mpsc::Sender<bool>, std::thread::JoinHandle<()>)>>,
    edit: tokio::sync::Mutex<()>,
}
impl SystemState {
    pub(crate) async fn save_user_display_name(&self, app: &tauri::AppHandle, name: &str) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("Informe o nome pelo qual quer ser chamado.".into());
        }
        let _edit = self.edit.lock().await;
        {
            let mut store = self.store.lock().map_err(|_| "Preferências indisponíveis.")?;
            let store = store.as_mut().ok_or("Preferências ainda não carregadas.")?.as_mut().map_err(|error| error.clone())?;
            let mut preferences = store.preferences.clone();
            preferences.user_display_name = name.into();
            store.save(preferences)?;
        }
        self.changed(app);
        Ok(())
    }

    pub(crate) async fn save_computer_mode(
        &self,
        app: &tauri::AppHandle,
        mode: crate::agent::computer::ComputerMode,
    ) -> Result<(), String> {
        let _edit = self.edit.lock().await;
        {
            let mut store = self
                .store
                .lock()
                .map_err(|_| "Preferências indisponíveis.")?;
            let store = store
                .as_mut()
                .ok_or("Preferências ainda não carregadas.")?
                .as_mut()
                .map_err(|error| error.clone())?;
            let mut preferences = store.preferences.clone();
            preferences.computer_use_mode = mode;
            store.save(preferences)?;
        }
        self.changed(app);
        Ok(())
    }
    pub(crate) fn browser_preferences(
        &self,
    ) -> Result<crate::agent::browser::BrowserPreferences, String> {
        Ok(self.preferences()?.browser)
    }

    pub(crate) fn claude_preferences(&self) -> Result<crate::claude::ProviderPreferences, String> {
        Ok(self.preferences()?.claude)
    }

    pub(crate) fn muse_preferences(&self) -> Result<crate::claude::ProviderPreferences, String> {
        Ok(self.preferences()?.muse)
    }

    pub(crate) fn preferences(&self) -> Result<Preferences, String> {
        let store = self
            .store
            .lock()
            .map_err(|_| "Preferências indisponíveis.")?;
        Ok(store
            .as_ref()
            .ok_or("Preferências ainda não carregadas.")?
            .as_ref()
            .map_err(Clone::clone)?
            .preferences
            .clone())
    }
    #[cfg(all(
        feature = "browser-probe",
        any(target_os = "macos", target_os = "windows")
    ))]
    pub(crate) fn initialize_tray_probe(&self, path: PathBuf) -> Result<(), String> {
        *self
            .store
            .lock()
            .map_err(|_| "System preferences lock poisoned")? = Some(Store::open(path));
        Ok(())
    }
    fn snapshot(&self) -> Result<Snapshot, String> {
        self.snapshot_with_shells(crate::agent::shell::interactive_shells)
    }

    fn snapshot_with_shells(
        &self,
        terminal_shells: impl FnOnce() -> Vec<String>,
    ) -> Result<Snapshot, String> {
        let preferences = self.preferences()?;
        let (sleep_inhibited, sleep_error) = {
            let sleep = self
                .sleep
                .lock()
                .map_err(|_| "Estado de repouso indisponível.")?;
            (sleep.0, sleep.1.clone())
        };
        let notification_error = self
            .notification_error
            .lock()
            .map_err(|_| "Notificações indisponíveis.")?
            .clone();
        // Platform/font/shell probes may perform slow filesystem I/O. The
        // preference and status mutexes must already be released here.
        let available_terminal_fonts = available_terminal_fonts().to_vec();
        let terminal_font_error = terminal_font_error(
            preferences.terminal.font_family.as_deref(),
            &available_terminal_fonts,
        );
        let (resolved_terminal_shell, terminal_error) =
            match crate::agent::shell::interactive_shell(&preferences.terminal) {
                Ok(path) => (Some(path.to_string_lossy().into_owned()), None),
                Err(error) => (None, Some(error)),
            };
        Ok(Snapshot {
            preferences,
            tray_supported: cfg!(any(target_os = "macos", target_os = "windows")),
            sleep_inhibited,
            sleep_error,
            notification_error,
            available_terminal_shells: terminal_shells(),
            available_terminal_fonts,
            resolved_terminal_shell,
            terminal_error,
            terminal_font_error,
            companion_supported: crate::companion::SUPPORTED,
            companion_error: None,
        })
    }
    pub(crate) fn changed(&self, app: &tauri::AppHandle) {
        crate::agent::computer::configure(app);
        if let Ok(snapshot) = self.configured_snapshot(app) {
            let _ = app.emit("app:accent-color", &snapshot.preferences.accent_color);
            let _ = app.emit("system:changed", snapshot);
        }
    }

    fn configured_snapshot(&self, app: &tauri::AppHandle) -> Result<Snapshot, String> {
        let mut snapshot = self.snapshot()?;
        snapshot.companion_error = crate::companion::error(app);
        if snapshot.preferences.chat_title_model.is_none()
            && snapshot.preferences.prompt_refinement_model.is_none()
            && snapshot.preferences.message_prediction_model.is_none()
        {
            return Ok(snapshot);
        }
        let home = app
            .path()
            .home_dir()
            .map_err(|_| "Pasta pessoal indisponível.")?;
        snapshot.preferences.chat_title_model = app
            .state::<crate::persistence::AppState>()
            .with_connection(&home, |db| {
                resolved_chat_title_model(db, &snapshot.preferences)
            })
            .map_err(|_| "Não foi possível ler o modelo dos títulos.")?;
        snapshot.preferences.prompt_refinement_model = app
            .state::<crate::persistence::AppState>()
            .with_connection(&home, |db| {
                resolved_prompt_refinement_model(db, &snapshot.preferences)
            })
            .map_err(|_| "Não foi possível ler o modelo de refinamento.")?;
        snapshot.preferences.message_prediction_model = app
            .state::<crate::persistence::AppState>()
            .with_connection(&home, |db| {
                resolved_message_prediction_model(db, &snapshot.preferences)
            })
            .map_err(|_| "Não foi possível ler o modelo das previsões.")?;
        Ok(snapshot)
    }
    fn notification_result(&self, app: &tauri::AppHandle, result: &Result<(), String>) {
        if let Ok(mut error) = self.notification_error.lock() {
            *error = result.as_ref().err().cloned();
        }
        self.changed(app);
    }
    pub fn shutdown(&self) {
        if let Ok(mut worker) = self.worker.lock() {
            if let Some((stop, join)) = worker.take() {
                let _ = stop.send(true);
                let _ = join.join();
            }
        }
    }

    pub(crate) fn reload_from_disk(
        &self,
        app: &tauri::AppHandle,
        home: &Path,
    ) -> Result<(), String> {
        let store = Store::open(crate::data_dir::root(home).join("system.json"))?;
        let terminal = store.preferences.terminal.clone();
        *self
            .store
            .lock()
            .map_err(|_| "Preferências indisponíveis.")? = Some(Ok(store));
        app.state::<crate::agent::AgentState>()
            .terminals
            .set_preferences(terminal);
        if let Ok(worker) = self.worker.lock() {
            if let Some((wake, _)) = worker.as_ref() {
                let _ = wake.send(false);
            }
        }
        crate::companion::configure(app);
        self.changed(app);
        Ok(())
    }
}

pub(crate) fn backup_preferences(home: &Path) -> Result<Preferences, String> {
    Store::open(crate::data_dir::root(home).join("system.json")).map(|store| store.preferences)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ImportNormalization {
    pub terminal_shell_reset: bool,
    pub terminal_font_reset: bool,
}

/// Keeps a portable backup from persisting a shell path or font that is not
/// usable on the destination. The stored preferences remain otherwise intact.
pub(crate) fn normalize_imported_preferences(
    preferences: &mut Preferences,
    source_platform: Option<&str>,
) -> ImportNormalization {
    preferences.remove_retired_provider_choices();
    let mut normalization = ImportNormalization::default();
    if source_platform.is_some_and(|source| source != std::env::consts::OS)
        && (preferences.terminal.shell.is_some() || !preferences.terminal.arguments.is_empty())
    {
        preferences.terminal.shell = None;
        preferences.terminal.arguments.clear();
        normalization.terminal_shell_reset = true;
    }
    if terminal_font_error(
        preferences.terminal.font_family.as_deref(),
        available_terminal_fonts(),
    )
    .is_some()
    {
        preferences.terminal.font_family = None;
        normalization.terminal_font_reset = true;
    }
    normalization
}

// The assertion is created and dropped on one dedicated thread (required on Windows).
pub fn setup(app: &tauri::AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let state = app.state::<SystemState>();
    let store = Store::open(crate::data_dir::root(&app.path().home_dir()?).join("system.json"));
    if let Ok(store) = &store {
        app.state::<crate::agent::AgentState>()
            .terminals
            .set_preferences(store.preferences.terminal.clone());
    }
    *state
        .store
        .lock()
        .map_err(|_| "System preferences lock poisoned")? = Some(store);
    crate::agent::computer::configure(app);
    if let Err(error) = notifications::setup(app) {
        *state
            .notification_error
            .lock()
            .map_err(|_| "Notification state lock poisoned")? = Some(error);
    }
    unread::setup(app);
    let (send, receive) = mpsc::channel();
    let handle = app.clone();
    let worker = std::thread::Builder::new()
        .name("jarvis-power".into())
        .spawn(move || {
            let state = handle.state::<SystemState>();
            let mut power = Power::default();
            loop {
                let active = handle
                    .state::<crate::agent::AgentState>()
                    .has_active_chats();
                let desired = state
                    .preferences()
                    .is_ok_and(|p| p.prevent_sleep.inhibit(active));
                let previous = state.sleep.lock().ok().map(|status| status.clone());
                power.reconcile(desired, std::time::Instant::now(), || {
                    keepawake::Builder::default()
                        .idle(true)
                        .app_name("Mutira")
                        .app_reverse_domain("com.foxtag.jarvis")
                        .reason("Mutira: impedir repouso durante o trabalho")
                        .create()
                        .map_err(|_| "Não foi possível impedir o repouso neste sistema.".into())
                });
                let status = power.status();
                if previous.as_ref() != Some(&status) {
                    if let Ok(mut current) = state.sleep.lock() {
                        *current = status;
                    }
                    state.changed(&handle);
                }
                match receive.recv_timeout(Duration::from_millis(500)) {
                    Ok(true) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    _ => {}
                }
            }
            drop(power);
        })?;
    *state
        .worker
        .lock()
        .map_err(|_| "System worker lock poisoned")? = Some((send, worker));
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Notice {
    Completed,
    Question,
    Validation,
    Paused,
    Failed,
}
impl Notice {
    fn title(self) -> &'static str {
        match self {
            Self::Completed => "Trabalho concluído",
            Self::Question => "Aguardando sua resposta",
            Self::Validation => "Validação disponível",
            Self::Paused => "Execução pausada",
            Self::Failed => "Conversa interrompida por erro",
        }
    }
}

pub(crate) fn notify(
    app: &tauri::AppHandle,
    conversation_id: &str,
    event_id: &str,
    notice: Notice,
) {
    let system = app.state::<SystemState>();
    // OS banners and in-app unread marks share the event source, not preferences.
    let event_key = format!("{conversation_id}/{event_id}/{notice:?}");
    let fresh = system
        .recent
        .lock()
        .is_ok_and(|mut recent| recent.insert(event_key.clone()));
    if !fresh {
        return;
    }
    let app = app.clone();
    let id = conversation_id.to_owned();
    tauri::async_runtime::spawn(async move {
        if let Err(error) = unread::notify(&app, id.clone(), event_key).await {
            let _ = app.emit("unread:error", error);
        }
        let lookup_app = app.clone();
        let body = tauri::async_runtime::spawn_blocking(move || {
            let home = lookup_app.path().home_dir().ok()?;
            crate::library::notification_names(
                &lookup_app.state::<crate::persistence::AppState>(),
                &home,
                &id,
            )
            .ok()
        })
        .await
        .ok()
        .flatten();
        // Deleted conversations cannot generate stale notifications.
        let Some((project, chat)) = body else {
            return;
        };
        let system = app.state::<SystemState>();
        if !system.preferences().is_ok_and(|p| p.notifications) {
            return;
        }
        let result = notifications::show(notice.title(), &format!("{project} · {chat}")).await;
        system.notification_result(&app, &result);
    });
}

pub(crate) fn notifications_enabled(app: &tauri::AppHandle) -> bool {
    app.state::<SystemState>()
        .preferences()
        .is_ok_and(|preferences| preferences.notifications)
}

pub(crate) fn notify_usage_limit(app: &tauri::AppHandle, title: &str, body: &str) {
    if !notifications_enabled(app) {
        return;
    }
    let app = app.clone();
    let title = title.to_owned();
    let body = body.to_owned();
    tauri::async_runtime::spawn(async move {
        let system = app.state::<SystemState>();
        let result = notifications::show(&title, &body).await;
        system.notification_result(&app, &result);
    });
}

#[tauri::command]
pub fn get_system_preferences(
    app: tauri::AppHandle,
    state: tauri::State<'_, SystemState>,
) -> Result<Snapshot, String> {
    state.configured_snapshot(&app)
}

#[tauri::command]
pub fn get_accent_color(state: tauri::State<'_, SystemState>) -> Result<String, String> {
    state.preferences().map(|preferences| preferences.accent_color)
}

#[tauri::command]
pub async fn save_accent_color(
    app: tauri::AppHandle,
    state: tauri::State<'_, SystemState>,
    color: String,
) -> Result<String, String> {
    if !valid_accent_color(&color) {
        return Err("Informe uma cor de destaque no formato #RRGGBB.".into());
    }
    let color = color.to_ascii_lowercase();
    let _edit = state.edit.lock().await;
    {
        let mut store = state
            .store
            .lock()
            .map_err(|_| "Preferências indisponíveis.")?;
        let store = store
            .as_mut()
            .ok_or("Preferências ainda não carregadas.")?
            .as_mut()
            .map_err(|error| error.clone())?;
        let mut next = store.preferences.clone();
        next.accent_color.clone_from(&color);
        store.save(next)?;
    }
    let _ = app.emit("app:accent-color", &color);
    Ok(color)
}

#[tauri::command]
pub(crate) async fn save_claude_provider_preferences(
    app: tauri::AppHandle,
    state: tauri::State<'_, SystemState>,
    mut preferences: crate::claude::ProviderPreferences,
) -> Result<crate::claude::ProviderPreferences, String> {
    preferences.validate()?;
    preferences.disabled_models.sort();
    preferences.disabled_models.dedup();
    let _edit = state.edit.lock().await;
    {
        let mut store = state
            .store
            .lock()
            .map_err(|_| "Preferências indisponíveis.")?;
        let store = store
            .as_mut()
            .ok_or("Preferências ainda não carregadas.")?
            .as_mut()
            .map_err(|error| error.clone())?;
        let mut next = store.preferences.clone();
        next.claude = preferences.clone();
        store.save(next)?;
    }
    state.changed(&app);
    Ok(preferences)
}

fn validate_muse_preferences(
    preferences: &crate::claude::ProviderPreferences,
) -> Result<(), String> {
    if preferences.disabled_models.len() > 256 {
        return Err("Selecione até 256 modelos do Muse Code.".into());
    }
    for model in &preferences.disabled_models {
        crate::muse::validate_selection(model, None)?;
    }
    Ok(())
}

#[tauri::command]
pub(crate) async fn set_muse_preferences(
    app: tauri::AppHandle,
    state: tauri::State<'_, SystemState>,
    mut preferences: crate::claude::ProviderPreferences,
) -> Result<crate::claude::ProviderPreferences, String> {
    validate_muse_preferences(&preferences)?;
    preferences.disabled_models.sort();
    preferences.disabled_models.dedup();
    let _edit = state.edit.lock().await;
    {
        let mut store = state
            .store
            .lock()
            .map_err(|_| "Preferências indisponíveis.")?;
        let store = store
            .as_mut()
            .ok_or("Preferências ainda não carregadas.")?
            .as_mut()
            .map_err(|error| error.clone())?;
        let mut next = store.preferences.clone();
        next.muse = preferences.clone();
        store.save(next)?;
    }
    state.changed(&app);
    Ok(preferences)
}

#[tauri::command]
pub async fn save_system_preferences(
    app: tauri::AppHandle,
    state: tauri::State<'_, SystemState>,
    providers: tauri::State<'_, crate::persistence::AppState>,
    oauth: tauri::State<'_, crate::openai_codex::OpenAiCodexState>,
    mut preferences: Preferences,
) -> Result<Snapshot, String> {
    let _edit = state.edit.lock().await;
    let previous_preferences = state.preferences()?;
    preferences.accent_color.clone_from(&previous_preferences.accent_color);
    preferences.user_display_name = preferences.user_display_name.trim().to_owned();
    preferences.validate()?;
    let home = app
        .path()
        .home_dir()
        .map_err(|_| "Pasta pessoal indisponível.")?;
    for (previous, next, key) in [
        (
            &previous_preferences.chat_title_model,
            &preferences.chat_title_model,
            CHAT_TITLE_MODEL_KEY,
        ),
        (
            &previous_preferences.prompt_refinement_model,
            &preferences.prompt_refinement_model,
            PROMPT_REFINEMENT_MODEL_KEY,
        ),
        (
            &previous_preferences.message_prediction_model,
            &preferences.message_prediction_model,
            MESSAGE_PREDICTION_MODEL_KEY,
        ),
    ] {
        let resolved = previous
            .as_ref()
            .map(|choice| {
                providers
                    .with_connection(&home, |db| crate::model_bindings::resolve(db, key, choice))
            })
            .transpose()
            .map_err(|_| "Não foi possível ler o modelo configurado.")?;
        let Some(choice) = next
            .as_ref()
            .filter(|choice| Some(*choice) != resolved.as_ref())
        else {
            continue;
        };
        let providers = providers.inner().clone();
        let oauth = oauth.inner().clone();
        let home = home.clone();
        let choice = choice.clone();
        tauri::async_runtime::spawn_blocking(move || {
            crate::agent::workflow::settings::validate_choice(&providers, &oauth, &home, &choice)
        })
        .await
        .map_err(|_| "Não foi possível validar o modelo configurado.")?
        .map_err(|error| error.message().to_owned())?;
    }
    // Fail a stale or misspelled custom executable before persisting it. Any
    // already-running PTY remains alive because only future spawns read this value.
    if preferences.terminal.shell != state.preferences()?.terminal.shell {
        crate::agent::shell::interactive_shell(&preferences.terminal)?;
    }
    if preferences.notifications && !state.preferences()?.notifications {
        let result = notifications::authorize().await;
        state.notification_result(&app, &result);
        result?;
    }
    {
        let mut store = state
            .store
            .lock()
            .map_err(|_| "Preferências indisponíveis.")?;
        store
            .as_mut()
            .ok_or("Preferências ainda não carregadas.")?
            .as_mut()
            .map_err(|error| error.clone())?
            .save(preferences.clone())?;
    }
    providers
        .with_connection(&home, |db| {
            for key in [
                CHAT_TITLE_MODEL_KEY,
                PROMPT_REFINEMENT_MODEL_KEY,
                MESSAGE_PREDICTION_MODEL_KEY,
            ] {
                crate::model_bindings::forget_item(db, key)?;
            }
            Ok::<_, crate::persistence::PersistenceError>(())
        })
        .map_err(|_| "Não foi possível atualizar os modelos auxiliares.")?;
    if !preferences.message_predictions_enabled
        || previous_preferences.message_prediction_model != preferences.message_prediction_model
    {
        app.state::<crate::agent::AgentState>()
            .cancel_message_predictions(&app);
    }
    app.state::<crate::agent::AgentState>()
        .terminals
        .set_preferences(preferences.terminal);
    if let Ok(worker) = state.worker.lock() {
        if let Some((wake, _)) = worker.as_ref() {
            let _ = wake.send(false);
        }
    }
    crate::companion::configure(&app);
    state.changed(&app);
    let _ = unread::refresh(&app).await;
    state.configured_snapshot(&app)
}

#[tauri::command]
pub async fn test_system_notification(
    app: tauri::AppHandle,
    state: tauri::State<'_, SystemState>,
) -> Result<(), String> {
    if !state.preferences()?.notifications {
        return Err("Ative as notificações para testar.".into());
    }
    let result = async {
        notifications::authorize().await?;
        notifications::show(
            "Mutira · Notificação de teste",
            "Você receberá avisos de conclusão, perguntas e erros das suas conversas.",
        )
        .await
    }
    .await;
    state.notification_result(&app, &result);
    result
}
