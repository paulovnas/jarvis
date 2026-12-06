//! Bot profiles own inference selection. Chat options only carry the accepted snapshot.
use super::*;
use crate::bots::{BotProfile, ConversationRoute};
use rusqlite::OptionalExtension;
use workflow::settings::{self, ModelChoice};

pub(crate) async fn default_choice(app: &tauri::AppHandle) -> Result<ModelChoice, AgentError> {
    let state = app.state::<AppState>().inner().clone();
    let oauth = app.state::<OpenAiCodexState>().inner().clone();
    let home = app.path().home_dir().map_err(|_| AgentError::storage())?;
    let configured = tauri::async_runtime::spawn_blocking(move || {
        let model =
            state.with_connection::<_, crate::persistence::PersistenceError>(&home, |db| {
                Ok(db
                    .query_row(
                        "SELECT model FROM bots WHERE id=?1",
                        [crate::bots::PRIMARY_BOT_ID],
                        |row| row.get::<_, Option<String>>(0),
                    )
                    .optional()?
                    .flatten())
            })?;
        let choice = model.and_then(|value| serde_json::from_str(&value).ok());
        Ok::<_, AgentError>(
            choice.filter(|choice| validate_for_turn(&state, &oauth, &home, choice).is_ok()),
        )
    })
    .await
    .map_err(|_| AgentError::internal())??;
    if let Some(choice) = configured {
        return Ok(choice);
    }
    let options = companion_chat::first_enabled_model(app)
        .await
        .map_err(|_| unavailable())?;
    Ok(settings::chat::effective_choice(&options, None))
}

fn unavailable() -> AgentError {
    AgentError::new(
        "bot_model_required",
        "Escolha um modelo disponível no perfil do bot.",
    )
}

/// Called on a blocking thread, outside the application database lock.
pub(super) fn resolve(
    bot: &BotProfile,
    app: Option<&tauri::AppHandle>,
) -> Result<ModelChoice, AgentError> {
    if let Some(choice) = &bot.model {
        return Ok(choice.clone());
    }
    let app = app.ok_or_else(unavailable)?;
    tauri::async_runtime::block_on(default_choice(app))
}

pub(super) fn apply(choice: &ModelChoice, options: &mut TurnOptions) {
    choice.apply(options);
    options.model_selection = Some(choice.clone());
}

pub(super) fn validate_for_turn(
    state: &AppState,
    oauth: &OpenAiCodexState,
    home: &Path,
    choice: &ModelChoice,
) -> Result<(), AgentError> {
    validate_routes(choice, |target| validate_target(state, oauth, home, target))
}

pub(super) fn validate_target(
    state: &AppState,
    oauth: &OpenAiCodexState,
    home: &Path,
    target: &ModelChoice,
) -> Result<(), AgentError> {
    settings::validate_target(state, oauth, home, target)?;
    match target.executor {
        crate::claude::Executor::Claude if crate::claude::executable().is_none() => {
            Err(AgentError::new(
                "claude_provider",
                "Instale o CLI oficial do Claude Code e conecte sua conta.",
            ))
        }
        crate::claude::Executor::Muse if crate::muse::executable().is_none() => {
            Err(AgentError::new(
                "muse_provider",
                "Instale o CLI oficial do Muse Code para usar a assinatura.",
            ))
        }
        _ => Ok(()),
    }
}

fn validate_routes(
    choice: &ModelChoice,
    validate: impl Fn(&ModelChoice) -> Result<(), AgentError>,
) -> Result<(), AgentError> {
    choice.validate_shape()?;
    // Admission keeps the owner choice as the turn snapshot. The runner records a
    // switch after it observes a provider failure on the current execution.
    validate(choice).or_else(|error| {
        if model_fallback::bot_target_unavailable(&error)
            && choice
                .fallback
                .as_deref()
                .is_some_and(|secondary| validate(secondary).is_ok())
        {
            Ok(())
        } else {
            Err(error)
        }
    })
}

pub(super) fn by_speaker(
    db: &rusqlite::Connection,
    conversation: &str,
    speaker: &bot_runtime::Speaker,
) -> Result<BotProfile, AgentError> {
    match crate::bots::conversation_route(db, conversation)? {
        Some(ConversationRoute::Direct(bot)) if bot.id == speaker.id => Ok(*bot),
        Some(ConversationRoute::Group { members, .. }) => {
            Ok(bot_runtime::member(&members, &speaker.id)?.clone())
        }
        _ => Err(AgentError::new(
            "bot_unavailable",
            "O bot não faz mais parte desta conversa.",
        )),
    }
}

pub(super) fn default_recipient_model(route: &ConversationRoute) -> Option<&ModelChoice> {
    match route {
        ConversationRoute::Direct(bot) => bot.model.as_ref(),
        ConversationRoute::Group {
            admin_bot_id,
            members,
        } => members
            .iter()
            .find(|bot| &bot.id == admin_bot_id)
            .and_then(|bot| bot.model.as_ref()),
    }
}

/// Preserve a secondary already confirmed for this turn while the owner choice matches.
pub(super) fn on_confirmed_secondary(turn: &StoredTurn, choice: &ModelChoice) -> bool {
    let options = &turn.turn.options;
    options.model_selection.as_ref() == Some(choice)
        && model_fallback::used(turn)
        && choice.fallback.as_ref().is_some_and(|fallback| {
            options.executor == fallback.executor
                && options.account == fallback.account
                && options.model == fallback.model
                && options.reasoning == fallback.reasoning
                && options.service_tier == fallback.service_tier
        })
}

pub(super) async fn refresh(
    session: &Arc<Session>,
    owner: &str,
    app: Option<&tauri::AppHandle>,
    state: &AppState,
    oauth: &OpenAiCodexState,
    home: &Path,
) -> Result<Option<ModelChoice>, AgentError> {
    let Some((turn_id, speaker)) = ({
        let data = session.data.lock().map_err(|_| AgentError::internal())?;
        let turn = data.turns.last().ok_or_else(AgentError::internal)?;
        turn.turn
            .bot_speaker
            .clone()
            .map(|speaker| (turn.turn.id.clone(), speaker))
    }) else {
        return Ok(None);
    };
    let lookup_state = state.clone();
    let lookup_home = home.to_owned();
    let owner = owner.to_owned();
    let app = app.cloned();
    let choice = tauri::async_runtime::spawn_blocking(move || {
        let bot =
            lookup_state.with_connection(&lookup_home, |db| by_speaker(db, &owner, &speaker))?;
        resolve(&bot, app.as_ref())
    })
    .await
    .map_err(|_| AgentError::internal())??;
    let changed = {
        let data = session.data.lock().map_err(|_| AgentError::internal())?;
        let turn = data
            .turns
            .last()
            .filter(|turn| turn.turn.id == turn_id)
            .ok_or_else(AgentError::cancelled)?;
        !on_confirmed_secondary(turn, &choice)
            && (turn.turn.options.model_selection.as_ref() != Some(&choice)
                || settings::chat::effective_choice(&turn.turn.options, None) != choice)
    };
    if !changed {
        return Ok(None);
    }
    let state = state.clone();
    let oauth = oauth.clone();
    let home = home.to_owned();
    let validation = choice.clone();
    tauri::async_runtime::spawn_blocking(move || {
        validate_for_turn(&state, &oauth, &home, &validation)
    })
    .await
    .map_err(|_| AgentError::internal())??;
    let selected = choice.clone();
    session
        .update_async(move |data| update_turn(data, &selected))
        .await?;
    Ok(Some(choice))
}

fn update_turn(data: &mut SessionData, choice: &ModelChoice) {
    let turn = data.turns.last_mut().expect("active bot turn");
    let previous = settings::chat::effective_choice(&turn.turn.options, None);
    if model_fallback::used(turn)
        || previous.executor != choice.executor
        || previous.account != choice.account
        || previous.model != choice.model
    {
        turn.wire.push(json!({
            "role": "user",
            "_jarvis_runtime": true,
            "_jarvis_retry_model": {"from": previous, "to": choice},
            "content":"Continue the current task using the bot owner's configured model. Preserve confirmed tool results and avoid repeating completed actions.",
        }));
        turn.turn.context_window = None;
        if let Some(context) = &mut data.extras.context {
            context.measured = None;
        }
    }
    apply(choice, &mut turn.turn.options);
}

#[cfg(test)]
mod tests;
