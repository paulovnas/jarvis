use super::*;
use crate::bots::{self, ConversationRoute};
use rusqlite::{params, Connection};
use tauri::{AppHandle, State};

pub(super) const EMOJIS: &[&str] = &[
    "👍", "👀", "❤️", "🎉", "😂", "✅", "🙌", "🙏", "🔥", "🚀", "👏", "🤔", "🫡",
];
const MAX_IDS: usize = 64;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum MessageKind {
    User,
    Correction,
    Group,
    Response,
}

impl MessageKind {
    pub(super) fn key(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Correction => "correction",
            Self::Group => "group",
            Self::Response => "response",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct MessageTarget {
    pub(super) turn_id: String,
    pub(super) kind: MessageKind,
    pub(super) message_id: String,
}

impl MessageTarget {
    pub(super) fn exists_in(&self, turn: &Turn) -> bool {
        match self.kind {
            MessageKind::User => self.message_id == turn.id,
            MessageKind::Response => {
                self.message_id == turn.id
                    && turn.status == TurnStatus::Completed
                    && turn
                        .lsp_final_response()
                        .as_deref()
                        .or_else(|| turn.steps.last().map(|step| step.text.as_str()))
                        .is_some_and(|text| !text.trim().is_empty())
            }
            MessageKind::Correction => turn
                .auxiliary_messages
                .iter()
                .any(|m| m.id == self.message_id),
            MessageKind::Group => turn.bot_messages.iter().any(|m| m.id == self.message_id),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Reaction {
    turn_id: String,
    kind: String,
    message_id: String,
    actor_id: String,
    actor_name: String,
    emoji: String,
}

fn unavailable() -> AgentError {
    AgentError::new(
        "chat_reaction",
        "A mensagem ou a conversa desta reação não está mais disponível.",
    )
}

fn validate_id(id: &str) -> Result<(), AgentError> {
    if id.is_empty() || id.len() > 256 || id.chars().any(char::is_control) {
        return Err(unavailable());
    }
    Ok(())
}

pub(super) fn validate_emoji(emoji: &str) -> Result<&str, AgentError> {
    let emoji = if emoji == "❤" { "❤️" } else { emoji };
    EMOJIS.contains(&emoji).then_some(emoji).ok_or_else(|| {
        AgentError::new(
            "chat_reaction",
            "Escolha um dos emojis disponíveis para a reação.",
        )
    })
}

fn actor_name(db: &Connection, conversation_id: &str, actor: &str) -> Result<String, AgentError> {
    let route = bots::conversation_route(db, conversation_id)?.ok_or_else(unavailable)?;
    match route {
        _ if actor.is_empty() => Ok("Você".into()),
        ConversationRoute::Direct(bot) if bot.id == actor => Ok(bot.name),
        ConversationRoute::Group { members, .. } => members
            .into_iter()
            .find(|member| member.id == actor)
            .map(|member| member.name)
            .ok_or_else(unavailable),
        _ => Err(unavailable()),
    }
}

fn write(
    db: &Connection,
    conversation_id: &str,
    target: &MessageTarget,
    actor: &str,
    name: &str,
    emoji: &str,
    enabled: bool,
) -> Result<bool, AgentError> {
    let kind = target.kind.key();
    let changes = if enabled {
        db.execute(
            "INSERT OR IGNORE INTO chat_reactions
             (conversation_id, turn_id, message_kind, message_id, actor_id, actor_name, emoji)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                conversation_id,
                target.turn_id,
                kind,
                target.message_id,
                actor,
                name,
                emoji
            ],
        )
    } else {
        db.execute(
            "DELETE FROM chat_reactions WHERE conversation_id=?1 AND turn_id=?2 AND
             message_kind=?3 AND message_id=?4 AND actor_id=?5 AND emoji=?6",
            params![
                conversation_id,
                target.turn_id,
                kind,
                target.message_id,
                actor,
                emoji
            ],
        )
    }
    .map_err(crate::persistence::PersistenceError::from)?;
    Ok(changes != 0)
}

fn read(
    db: &Connection,
    conversation_id: &str,
    turn_ids: &[String],
) -> Result<Vec<Reaction>, AgentError> {
    db.prepare(
        "SELECT turn_id, message_kind, message_id, actor_id, actor_name, emoji
         FROM chat_reactions WHERE conversation_id=?1 AND turn_id IN (SELECT value FROM json_each(?2))
         ORDER BY rowid",
    )
    .and_then(|mut query| {
        query
            .query_map(params![conversation_id, json!(turn_ids).to_string()], |row| {
                Ok(Reaction {
                    turn_id: row.get(0)?,
                    kind: row.get(1)?,
                    message_id: row.get(2)?,
                    actor_id: row.get(3)?,
                    actor_name: row.get(4)?,
                    emoji: row.get(5)?,
                })
            })?
            .collect()
    })
    .map_err(crate::persistence::PersistenceError::from)
    .map_err(Into::into)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Change {
    pub(super) target: MessageTarget,
    pub(super) emoji: String,
    pub(super) enabled: bool,
}

pub(super) fn set(
    state: &AppState,
    home: &Path,
    histories: &history::HistoryState,
    session: &Session,
    actor: &str,
    change: &Change,
) -> Result<bool, AgentError> {
    let target = &change.target;
    validate_id(&target.turn_id)?;
    validate_id(&target.message_id)?;
    let emoji = validate_emoji(&change.emoji)?;
    let data = session.data.lock().map_err(|_| AgentError::internal())?;
    let present = match data
        .turns
        .iter()
        .find(|stored| stored.turn.id == target.turn_id)
    {
        Some(stored) => target.exists_in(&stored.turn),
        None => histories.matches_turn(&session.journal, &target.turn_id, |turn| {
            target.exists_in(turn)
        })?,
    };
    if !present {
        return Err(unavailable());
    }
    state.with_connection(home, |db| {
        let name = actor_name(db, &session.id, actor)?;
        write(db, &session.id, target, actor, &name, emoji, change.enabled)
    })
}

pub(super) fn notify(app: &AppHandle, conversation_id: &str) {
    let _ = app.emit("chat:reactions-changed", conversation_id);
}

pub(super) fn clear(state: &AppState, home: &Path, conversation_id: &str) {
    let _ = state.with_connection::<_, crate::persistence::PersistenceError>(home, |db| {
        db.execute(
            "DELETE FROM chat_reactions WHERE conversation_id=?1",
            [conversation_id],
        )?;
        Ok(())
    });
}

#[tauri::command]
pub(crate) async fn list_chat_reactions(
    app: AppHandle,
    state: State<'_, AppState>,
    conversation_id: String,
    turn_ids: Vec<String>,
) -> Result<Vec<Reaction>, AgentError> {
    if turn_ids.len() > MAX_IDS {
        return Err(AgentError::new(
            "chat_reaction",
            "A página de reações é grande demais.",
        ));
    }
    for id in &turn_ids {
        validate_id(id)?;
    }
    let home = app.path().home_dir().map_err(|_| AgentError::storage())?;
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state.with_connection(&home, |db| {
            if !bots::migration_completed(db)?
                || !db
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM bots WHERE conversation_id=?1
                        UNION ALL SELECT 1 FROM bot_groups WHERE conversation_id=?1
                        UNION ALL SELECT 1 FROM bot_project_chats WHERE conversation_id=?1)",
                        [&conversation_id],
                        |row| row.get::<_, bool>(0),
                    )
                    .map_err(crate::persistence::PersistenceError::from)?
            {
                return Err(unavailable());
            }
            read(db, &conversation_id, &turn_ids)
        })
    })
    .await
    .map_err(|_| AgentError::internal())?
}

#[tauri::command]
pub(crate) async fn set_chat_reaction(
    app: AppHandle,
    state: State<'_, AppState>,
    agent: State<'_, AgentState>,
    conversation_id: String,
    change: Change,
) -> Result<(), AgentError> {
    let home = app.path().home_dir().map_err(|_| AgentError::storage())?;
    let session = agent
        .runtime_session(&app, &state, &conversation_id)
        .await?;
    let state = state.inner().clone();
    let histories = agent.histories.clone();
    let changed = tauri::async_runtime::spawn_blocking(move || {
        set(&state, &home, &histories, &session, "", &change)
    })
    .await
    .map_err(|_| AgentError::internal())??;
    if changed {
        notify(&app, &conversation_id);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reactions_survive_restart_without_leaking_to_other_messages_or_chats() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("reactions.sqlite");
        let target = MessageTarget {
            turn_id: "turn-one".into(),
            kind: MessageKind::User,
            message_id: "turn-one".into(),
        };
        {
            let mut db = Connection::open(&path).unwrap();
            crate::persistence::initialize_database(&mut db).unwrap();
            library::companion::ensure_global(&mut db, home.path()).unwrap();
            let project = library::companion::GLOBAL_PROJECT_ID;
            for chat in ["chat-one", "chat-two"] {
                db.execute(
                    "INSERT INTO conversations(id,project_id,title) VALUES(?1,?2,'Chat')",
                    params![chat, project],
                )
                .unwrap();
            }
            assert!(write(&db, "chat-one", &target, "bot-a", "Jarvito", "👀", true).unwrap());
            assert!(!write(&db, "chat-one", &target, "bot-a", "Jarvito", "👀", true).unwrap());
            assert!(write(&db, "chat-one", &target, "bot-a", "Jarvito", "👍", true).unwrap());
            assert!(write(&db, "chat-one", &target, "", "Você", "👀", true).unwrap());
            assert!(write(&db, "chat-one", &target, "", "Você", "👀", false).unwrap());
            let reply = MessageTarget {
                kind: MessageKind::Response,
                ..target.clone()
            };
            assert!(write(&db, "chat-one", &reply, "", "Você", "👀", true).unwrap());
            assert!(write(&db, "chat-two", &target, "", "Você", "🔥", true).unwrap());
        }
        let mut db = Connection::open(&path).unwrap();
        crate::persistence::initialize_database(&mut db).unwrap();
        let saved = read(&db, "chat-one", std::slice::from_ref(&target.turn_id)).unwrap();
        assert_eq!(
            saved
                .iter()
                .map(|r| (r.kind.as_str(), r.actor_name.as_str(), r.emoji.as_str()))
                .collect::<Vec<_>>(),
            [
                ("user", "Jarvito", "👀"),
                ("user", "Jarvito", "👍"),
                ("response", "Você", "👀"),
            ]
        );
        assert!(read(&db, "chat-one", &["unrelated".into()])
            .unwrap()
            .is_empty());
        db.execute("DELETE FROM conversations WHERE id='chat-one'", [])
            .unwrap();
        assert!(read(&db, "chat-one", std::slice::from_ref(&target.turn_id))
            .unwrap()
            .is_empty());
        assert_eq!(
            read(&db, "chat-two", &[target.turn_id]).unwrap()[0].emoji,
            "🔥"
        );
        assert!(validate_emoji("looks good").is_err());
        assert_eq!(validate_emoji("❤").unwrap(), "❤️");
    }
}
