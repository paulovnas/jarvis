use super::*;
use crate::bots::creation as store;

pub(super) fn model_schema() -> Value {
    json!({"type":"object","additionalProperties":false,"required":["model"],"properties":{
        "executor":{"type":"string","enum":["jarvis","claude","muse"]},
        "account":{"type":"string","maxLength":200,"description":"Exact provider alias for Mutira; omit for Claude or Muse."},
        "model":{"type":"string","minLength":1,"maxLength":200},
        "reasoning":{"type":["string","null"],"maxLength":40}
    }})
}

pub(super) fn definitions() -> [Value; 2] {
    [
        definition(
            CREATE,
            "Create a Bot at the person's explicit request. In a group it belongs to and joins that group. In Muti's direct chat it defaults to global; use scope with the exact project ID for a group-owned Bot. Supply owner instructions only as a verbatim excerpt from this user turn; omit when the user gave none. Use bot_models for a named model. This does not start an assignment.",
            json!({
                "name":{"type":"string","minLength":1,"maxLength":120},
                "description":{"type":"string","maxLength":2048},
                "instructions":{"type":"string","maxLength":crate::bots::MAX_DOCUMENT},
                "model":model_schema(),
                "scope":super::management::scope_schema()
            }),
            &["name"],
        ),
        definition(
            MODELS,
            "Look up enabled models and reasoning levels for a Bot when the user explicitly specified a model. Reuse exact executor, account, and model values.",
            json!({"query":{"type":"string","minLength":1,"maxLength":200}}),
            &["query"],
        ),
    ]
}

pub(super) async fn call(
    context: &Context,
    runtime: TurnRuntime<'_>,
    execution: &workflow::Execution,
    tool: &ToolCall,
    signal: watch::Receiver<bool>,
) -> Result<String, AgentError> {
    if *signal.borrow() {
        return Err(AgentError::cancelled());
    }
    let app = execution.native_app().ok_or_else(AgentError::internal)?;
    let request: Option<store::Request> = if tool.name == CREATE {
        Some(serde_json::from_value(tool.args.clone()).map_err(|_| {
            AgentError::new(
                "bot_creation_input",
                "Informe dados válidos para criar o bot.",
            )
        })?)
    } else {
        None
    };
    let turn_id = current_turn(
        execution.root(),
        &context.conversation_id,
        &context.profile.id,
        request
            .as_ref()
            .and_then(|request| request.instructions.as_deref()),
    )?;
    let origin = store::Origin {
        conversation_id: &context.conversation_id,
        turn_id: &turn_id,
        tool_id: &tool.id,
        actor_id: &context.profile.id,
    };
    let Some(request) = request else {
        runtime
            .state
            .with_connection(runtime.home, |db| store::check_permission(db, &origin))
            .map_err(creation_error)?;
        return models(app, tool.args["query"].as_str().unwrap_or_default()).await;
    };
    let existing = runtime
        .state
        .with_connection(runtime.home, |db| store::replay(db, &origin, &request))
        .map_err(creation_error)?;
    let receipt = if let Some(existing) = existing {
        existing
    } else {
        let model = match request.model.as_ref() {
            Some(model) => {
                let model = model.choice();
                workflow::settings::validate_choice(
                    runtime.state,
                    runtime.oauth,
                    runtime.home,
                    &model,
                )?;
                model
            }
            None => crate::agent::bot_model::default_choice(app).await?,
        };
        if *signal.borrow() {
            return Err(AgentError::cancelled());
        }
        if current_turn(
            execution.root(),
            origin.conversation_id,
            origin.actor_id,
            None,
        )? != turn_id
        {
            return Err(AgentError::cancelled());
        }
        runtime
            .state
            .with_connection(runtime.home, |db| {
                store::create(db, runtime.home, &origin, &request, &model)
            })
            .map_err(creation_error)?
    };
    let _ = app.emit("bots:changed", ());
    serde_json::to_string(&receipt).map_err(|_| AgentError::internal())
}

fn creation_error(error: crate::persistence::PersistenceError) -> AgentError {
    AgentError::new("bot_creation", &error.message)
}

pub(super) fn current_turn(
    session: &Session,
    conversation_id: &str,
    actor_id: &str,
    instructions: Option<&str>,
) -> Result<String, AgentError> {
    current_turn_with_excerpt(session, conversation_id, actor_id, instructions.map(|text| {
        (text, AgentError::new(
            "bot_owner_instructions",
            "Copie as instruções exatamente como aparecem no pedido do usuário ou deixe-as em branco.",
        ))
    }))
}

pub(super) fn current_turn_with_excerpt(
    session: &Session,
    conversation_id: &str,
    actor_id: &str,
    excerpt: Option<(&str, AgentError)>,
) -> Result<String, AgentError> {
    let data = session.data.lock().map_err(|_| AgentError::internal())?;
    let current = data
        .turns
        .last()
        .filter(|turn| {
            session.id == conversation_id
                && data
                    .active
                    .as_ref()
                    .is_some_and(|active| active.id == turn.turn.id)
                && turn.turn.options.mode == Mode::Build
                && turn
                    .turn
                    .bot_speaker
                    .as_ref()
                    .is_some_and(|bot| bot.id == actor_id)
        })
        .ok_or_else(AgentError::cancelled)?;
    let mut owner_content = std::iter::once(current.turn.user.as_str()).chain(
        current
            .turn
            .auxiliary_messages
            .iter()
            .filter(|message| {
                message
                    .bot_speaker
                    .as_ref()
                    .is_none_or(|bot| bot.id == actor_id)
            })
            .map(|message| message.content.as_str()),
    );
    if let Some((text, error)) = excerpt {
        let text = text.trim();
        if !text.is_empty() && !owner_content.any(|content| content.contains(text)) {
            return Err(error);
        }
    }
    Ok(current.turn.id.clone())
}

async fn models(app: &tauri::AppHandle, query: &str) -> Result<String, AgentError> {
    let query = query.trim().to_lowercase();
    let groups = serde_json::to_value(companion_chat::get_companion_models(app.clone()).await?)
        .map_err(|_| AgentError::internal())?;
    let result: Vec<_> = groups.as_array().into_iter().flatten().flat_map(|group| {
        let executor = group["executor"].as_str().unwrap_or("jarvis");
        let account = if executor == "jarvis" {
            group["provider"].as_str().unwrap_or_default()
        } else {
            ""
        };
        let query = query.as_str();
        group["models"].as_array().into_iter().flatten().filter_map(move |model| {
            let value = model["value"].as_str()?;
            let label = model["label"].as_str()?;
            if !value.to_lowercase().contains(query) && !label.to_lowercase().contains(query) {
                return None;
            }
            let id = if executor == "jarvis" {
                value.strip_prefix(account)?.strip_prefix('/')?
            } else {
                value
            };
            Some(json!({"executor":executor,"account":account,"model":id,"label":label,
                "reasoningLevels":model["reasoningLevels"],"defaultReasoningLevel":model["defaultReasoningLevel"]}))
        })
    }).take(32).collect();
    Ok(json!({"models":result}).to_string())
}
