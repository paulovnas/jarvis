//! Durable delivery and read evidence for public messages in Bot chats.
use super::{
    bot_runtime::{self, Speaker, HUMAN},
    history::HistoryState,
    now,
    reactions::{MessageKind, MessageTarget},
    AgentError, AgentState, Session,
};
use crate::{
    bots,
    persistence::{AppState, PersistenceError},
};
use rusqlite::{params, Connection};
use serde::Serialize;
use serde_json::json;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Emitter, Manager, State};

const MAX_PAGE: usize = 64;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ChatMessageReceipt {
    target: MessageTarget,
    sender: Speaker,
    recipient: Speaker,
    participants: Vec<ParticipantReceipt>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ParticipantReceipt {
    participant: Speaker,
    delivered_at: Option<i64>,
    seen_at: Option<i64>,
    unavailable_at: Option<i64>,
}

#[derive(Clone, Copy)]
pub(super) enum Stage {
    Delivered,
    Seen,
    Unavailable,
    Retry,
}

#[derive(Clone)]
pub(super) struct Store {
    app: AppHandle,
    state: AppState,
    home: PathBuf,
    conversation_id: String,
}

impl Store {
    pub(super) fn new(
        app: &AppHandle,
        state: &AppState,
        home: &Path,
        conversation_id: &str,
    ) -> Self {
        Self {
            app: app.clone(),
            state: state.clone(),
            home: home.into(),
            conversation_id: conversation_id.into(),
        }
    }

    pub(super) fn owns(&self, conversation_id: &str) -> bool {
        self.conversation_id == conversation_id
    }

    pub(super) fn track(&self, target: &MessageTarget, sender: &Speaker, recipient: &Speaker) {
        if !valid_target(target)
            || !valid_id(&sender.id)
            || !valid_id(&recipient.id)
            || sender.id == recipient.id
        {
            return;
        }
        let observer = (sender.id != HUMAN).then(|| bot_runtime::human(&self.home));
        self.record(|db| {
            track(
                db,
                &self.conversation_id,
                target,
                sender,
                recipient,
                observer.as_ref(),
                timestamp(),
            )
        });
    }

    pub(super) fn advance(&self, targets: &[MessageTarget], participant: &Speaker, stage: Stage) {
        if targets.is_empty() || !valid_id(&participant.id) || participant.id == HUMAN {
            return;
        }
        self.record(|db| {
            advance(
                db,
                &self.conversation_id,
                targets,
                &participant.id,
                stage,
                timestamp(),
            )
        });
    }

    fn record(&self, write: impl FnOnce(&mut Connection) -> rusqlite::Result<bool>) {
        let changed = self
            .state
            .with_connection(&self.home, |db| write(db).map_err(PersistenceError::from));
        // The journal and queue remain authoritative if the evidence write fails.
        if changed.unwrap_or(false) {
            notify(&self.app, &self.conversation_id);
        }
    }
}

fn notify(app: &AppHandle, conversation_id: &str) {
    let _ = app.emit("chat:message-receipts-changed", conversation_id);
}

fn timestamp() -> i64 {
    i64::try_from(now()).unwrap_or(i64::MAX)
}

fn origin(kind: MessageKind) -> &'static str {
    match kind {
        MessageKind::User | MessageKind::Correction => "human",
        MessageKind::Group => "group",
        MessageKind::Response => "response",
    }
}

fn valid_id(id: &str) -> bool {
    !id.trim().is_empty() && id.len() <= 256 && !id.chars().any(char::is_control)
}

fn valid_target(target: &MessageTarget) -> bool {
    valid_id(&target.turn_id) && valid_id(&target.message_id)
}

fn unavailable() -> AgentError {
    AgentError::new(
        "chat_message_receipt",
        "Os vistos desta conversa não estão disponíveis.",
    )
}

fn track(
    db: &mut Connection,
    conversation_id: &str,
    target: &MessageTarget,
    sender: &Speaker,
    recipient: &Speaker,
    observer: Option<&Speaker>,
    at: i64,
) -> rusqlite::Result<bool> {
    let tx = db.transaction()?;
    let origin = origin(target.kind);
    let kind = target.kind.key();
    let mut changed = tx.execute(
        "INSERT INTO chat_message_targets
         (conversation_id, origin, message_id, turn_id, kind, sender_id, sender_name, recipient_id, recipient_name)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT (conversation_id, origin, message_id) DO UPDATE SET
           turn_id=excluded.turn_id, kind=excluded.kind
         WHERE chat_message_targets.sender_id=excluded.sender_id
           AND chat_message_targets.recipient_id=excluded.recipient_id
           AND (chat_message_targets.turn_id != excluded.turn_id OR chat_message_targets.kind != excluded.kind)
           AND NOT EXISTS (SELECT 1 FROM chat_message_receipts r WHERE r.conversation_id=?1
             AND r.origin=?2 AND r.message_id=?3 AND r.delivered_at IS NOT NULL)",
        params![conversation_id, origin, target.message_id, target.turn_id, kind,
            sender.id, sender.name, recipient.id, recipient.name],
    )?;
    for participant in
        std::iter::once(recipient).chain(observer.filter(|human| human.id != recipient.id))
    {
        let delivered = (participant.id == HUMAN).then_some(at);
        changed += tx.execute(
            "INSERT OR IGNORE INTO chat_message_receipts
             (conversation_id, origin, message_id, participant_id, participant_name, delivered_at)
             SELECT conversation_id, origin, message_id, ?1, ?2, ?3 FROM chat_message_targets
             WHERE conversation_id=?4 AND origin=?5 AND message_id=?6 AND turn_id=?7 AND kind=?8
               AND sender_id=?9 AND recipient_id=?10",
            params![
                participant.id,
                participant.name,
                delivered,
                conversation_id,
                origin,
                target.message_id,
                target.turn_id,
                kind,
                sender.id,
                recipient.id
            ],
        )?;
    }
    tx.commit()?;
    Ok(changed != 0)
}

fn advance(
    db: &mut Connection,
    conversation_id: &str,
    targets: &[MessageTarget],
    participant: &str,
    stage: Stage,
    at: i64,
) -> rusqlite::Result<bool> {
    let (update, pending) = match stage {
        Stage::Delivered => ("delivered_at=?1, unavailable_at=NULL", "delivered_at IS NULL"),
        Stage::Seen => (
            "delivered_at=COALESCE(delivered_at,?1), seen_at=MAX(COALESCE(delivered_at,?1),?1), unavailable_at=NULL",
            "seen_at IS NULL AND (?5 != 'human' OR delivered_at IS NOT NULL)",
        ),
        Stage::Unavailable => ("unavailable_at=?1", "delivered_at IS NULL AND unavailable_at IS NULL"),
        Stage::Retry => ("unavailable_at=NULL", "delivered_at IS NULL AND unavailable_at IS NOT NULL"),
    };
    let tx = db.transaction()?;
    let mut changed = false;
    {
        let mut write = tx.prepare(&format!(
            "UPDATE chat_message_receipts SET {update}
             WHERE conversation_id=?2 AND origin=?3 AND message_id=?4 AND participant_id=?5
               AND {pending}
               AND EXISTS (SELECT 1 FROM chat_message_targets WHERE conversation_id=?2 AND origin=?3
                 AND message_id=?4 AND turn_id=?6 AND kind=?7
                 AND (recipient_id=?5 OR (?5='human' AND sender_id!='human')))"
        ))?;
        for target in targets {
            changed |= write.execute(params![
                at,
                conversation_id,
                origin(target.kind),
                target.message_id,
                participant,
                target.turn_id,
                target.kind.key()
            ])? != 0;
        }
    }
    tx.commit()?;
    Ok(changed)
}

fn read(
    db: &Connection,
    conversation_id: &str,
    turn_ids: &[String],
) -> rusqlite::Result<Vec<ChatMessageReceipt>> {
    let mut query = db.prepare(
        "SELECT t.turn_id, t.kind, t.message_id, t.sender_id, t.sender_name, t.recipient_id, t.recipient_name,
                r.participant_id, r.participant_name, r.delivered_at, r.seen_at, r.unavailable_at
         FROM chat_message_targets t JOIN chat_message_receipts r USING (conversation_id, origin, message_id)
         WHERE t.conversation_id=?1 AND t.turn_id IN (SELECT value FROM json_each(?2))
         ORDER BY t.turn_id, t.kind, t.message_id, r.participant_id != t.recipient_id, r.participant_id",
    )?;
    let rows = query.query_map(
        params![conversation_id, json!(turn_ids).to_string()],
        |row| {
            let kind = match row.get_ref(1)?.as_str()? {
                "user" => MessageKind::User,
                "correction" => MessageKind::Correction,
                "group" => MessageKind::Group,
                "response" => MessageKind::Response,
                _ => return Err(rusqlite::Error::InvalidQuery),
            };
            Ok((
                ChatMessageReceipt {
                    target: MessageTarget {
                        turn_id: row.get(0)?,
                        kind,
                        message_id: row.get(2)?,
                    },
                    sender: Speaker {
                        id: row.get(3)?,
                        name: row.get(4)?,
                    },
                    recipient: Speaker {
                        id: row.get(5)?,
                        name: row.get(6)?,
                    },
                    participants: Vec::new(),
                },
                ParticipantReceipt {
                    participant: Speaker {
                        id: row.get(7)?,
                        name: row.get(8)?,
                    },
                    delivered_at: row.get(9)?,
                    seen_at: row.get(10)?,
                    unavailable_at: row.get(11)?,
                },
            ))
        },
    )?;
    let mut receipts: Vec<ChatMessageReceipt> = Vec::new();
    for row in rows {
        let (mut receipt, participant) = row?;
        if let Some(previous) = receipts
            .last_mut()
            .filter(|previous| previous.target == receipt.target)
        {
            previous.participants.push(participant);
        } else {
            receipt.participants.push(participant);
            receipts.push(receipt);
        }
    }
    Ok(receipts)
}

pub(super) fn list(
    state: &AppState,
    home: &Path,
    conversation_id: &str,
    turn_ids: &[String],
) -> Result<Vec<ChatMessageReceipt>, AgentError> {
    if !valid_id(conversation_id)
        || turn_ids.len() > MAX_PAGE
        || turn_ids.iter().any(|id| !valid_id(id))
    {
        return Err(unavailable());
    }
    state.with_connection(home, |db| {
        if bots::conversation_route(db, conversation_id)?.is_none() {
            return Err(unavailable());
        }
        Ok(read(db, conversation_id, turn_ids).map_err(PersistenceError::from)?)
    })
}

fn mark_seen(
    state: &AppState,
    home: &Path,
    histories: &HistoryState,
    session: &Session,
    targets: &[MessageTarget],
) -> Result<bool, AgentError> {
    let data = session.data.lock().map_err(|_| AgentError::internal())?;
    let mut exposed = Vec::new();
    for target in targets {
        if !matches!(target.kind, MessageKind::Response | MessageKind::Group) {
            continue;
        }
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
        if present {
            exposed.push(target.clone());
        }
    }
    state.with_connection(home, |db| {
        if bots::conversation_route(db, &session.id)?.is_none() {
            return Err(unavailable());
        }
        Ok(!exposed.is_empty()
            && advance(db, &session.id, &exposed, HUMAN, Stage::Seen, timestamp())
                .map_err(PersistenceError::from)?)
    })
}

pub(super) fn clear(state: &AppState, home: &Path, conversation_id: &str) {
    let _ = state.with_connection::<_, PersistenceError>(home, |db| {
        db.execute(
            "DELETE FROM chat_message_targets WHERE conversation_id=?1",
            [conversation_id],
        )?;
        Ok(())
    });
}

#[tauri::command]
pub(crate) async fn list_chat_message_receipts(
    app: AppHandle,
    state: State<'_, AppState>,
    conversation_id: String,
    turn_ids: Vec<String>,
) -> Result<Vec<ChatMessageReceipt>, AgentError> {
    let home = app.path().home_dir().map_err(|_| AgentError::storage())?;
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || list(&state, &home, &conversation_id, &turn_ids))
        .await
        .map_err(|_| AgentError::internal())?
}

#[tauri::command]
pub(crate) async fn mark_chat_messages_seen(
    app: AppHandle,
    state: State<'_, AppState>,
    agent: State<'_, AgentState>,
    conversation_id: String,
    targets: Vec<MessageTarget>,
) -> Result<(), AgentError> {
    if !valid_id(&conversation_id)
        || targets.len() > MAX_PAGE
        || targets.iter().any(|target| !valid_target(target))
    {
        return Err(unavailable());
    }
    let home = app.path().home_dir().map_err(|_| AgentError::storage())?;
    let session = agent
        .runtime_session(&app, &state, &conversation_id)
        .await?;
    let state = state.inner().clone();
    let histories = agent.histories.clone();
    let changed = tauri::async_runtime::spawn_blocking(move || {
        mark_seen(&state, &home, &histories, &session, &targets)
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

    fn prepare_rooms(db: &Connection) {
        db.execute_batch(
            "PRAGMA foreign_keys=ON; CREATE TABLE conversations(id TEXT PRIMARY KEY);
            INSERT INTO conversations VALUES ('room-a'), ('room-b');",
        )
        .unwrap();
        db.execute_batch(include_str!("message_receipts.sql"))
            .unwrap();
    }

    fn room_database() -> Connection {
        let db = Connection::open_in_memory().unwrap();
        prepare_rooms(&db);
        db
    }

    fn speaker(id: &str) -> Speaker {
        Speaker {
            id: id.into(),
            name: id.into(),
        }
    }

    fn target(turn_id: &str, kind: MessageKind, message_id: &str) -> MessageTarget {
        MessageTarget {
            turn_id: turn_id.into(),
            kind,
            message_id: message_id.into(),
        }
    }

    #[test]
    fn receipt_timestamps_survive_database_reopen() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("receipts.sqlite");
        let mut db = Connection::open(&path).unwrap();
        prepare_rooms(&db);
        let opening = target("turn", MessageKind::User, "turn");
        let owner = speaker(HUMAN);
        let bot = speaker("bot");
        assert!(track(&mut db, "room-a", &opening, &owner, &bot, None, 1).unwrap());
        assert!(advance(&mut db, "room-a", &[opening], &bot.id, Stage::Seen, 9).unwrap());
        drop(db);

        let db = Connection::open(path).unwrap();
        let receipt = read(&db, "room-a", &["turn".into()]).unwrap();
        assert_eq!(receipt[0].recipient, bot);
        assert_eq!(receipt[0].participants[0].delivered_at, Some(9));
        assert_eq!(receipt[0].participants[0].seen_at, Some(9));
    }

    #[test]
    fn recipient_and_owner_have_independent_monotonic_evidence() {
        let mut db = room_database();
        let post = target("turn", MessageKind::Group, "peer-post");
        let page = ["turn".into()];
        assert!(track(
            &mut db,
            "room-a",
            &post,
            &speaker("admin"),
            &speaker("worker"),
            Some(&speaker(HUMAN)),
            10
        )
        .unwrap());
        let rows = read(&db, "room-a", &page).unwrap();
        assert_eq!(rows[0].participants[0].participant.id, "worker");
        assert_eq!(rows[0].participants[0].delivered_at, None);
        assert_eq!(rows[0].participants[1].participant.id, HUMAN);
        assert_eq!(rows[0].participants[1].delivered_at, Some(10));
        assert!(advance(
            &mut db,
            "room-a",
            std::slice::from_ref(&post),
            HUMAN,
            Stage::Seen,
            12
        )
        .unwrap());
        assert!(!advance(
            &mut db,
            "room-a",
            std::slice::from_ref(&post),
            "other",
            Stage::Seen,
            13
        )
        .unwrap());
        assert!(advance(
            &mut db,
            "room-a",
            std::slice::from_ref(&post),
            "worker",
            Stage::Unavailable,
            15
        )
        .unwrap());
        assert!(advance(
            &mut db,
            "room-a",
            std::slice::from_ref(&post),
            "worker",
            Stage::Retry,
            16
        )
        .unwrap());
        let waiting = read(&db, "room-a", &page).unwrap();
        assert_eq!(waiting[0].participants[0].unavailable_at, None);
        assert_eq!(waiting[0].participants[0].delivered_at, None);
        assert!(advance(
            &mut db,
            "room-a",
            std::slice::from_ref(&post),
            "worker",
            Stage::Delivered,
            20
        )
        .unwrap());
        assert!(advance(
            &mut db,
            "room-a",
            std::slice::from_ref(&post),
            "worker",
            Stage::Seen,
            19
        )
        .unwrap());
        assert!(!advance(
            &mut db,
            "room-a",
            std::slice::from_ref(&post),
            "worker",
            Stage::Seen,
            30
        )
        .unwrap());
        assert!(!advance(&mut db, "room-a", &[post], "worker", Stage::Unavailable, 31).unwrap());
        let rows = read(&db, "room-a", &page).unwrap();
        let participants = &rows[0].participants;
        assert_eq!(participants[0].delivered_at, Some(20));
        assert_eq!(participants[0].seen_at, Some(20));
        assert_eq!(participants[0].unavailable_at, None);
        assert_eq!(participants[1].seen_at, Some(12));
        assert!(read(&db, "room-b", &page).unwrap().is_empty());
    }

    #[test]
    fn restored_correction_keeps_its_identity_and_does_not_conflict_with_the_reply() {
        let mut db = room_database();
        let pending = target("active", MessageKind::Correction, "message");
        let opening = target("message", MessageKind::User, "message");
        let answer = target("message", MessageKind::Response, "message");
        let human = speaker(HUMAN);
        let bot = speaker("bot");
        assert!(track(&mut db, "room-a", &pending, &human, &bot, None, 10).unwrap());
        assert!(track(&mut db, "room-a", &opening, &human, &bot, None, 20).unwrap());
        assert!(!advance(&mut db, "room-a", &[pending], &bot.id, Stage::Seen, 22).unwrap());
        assert!(!advance(
            &mut db,
            "room-b",
            std::slice::from_ref(&opening),
            &bot.id,
            Stage::Seen,
            22
        )
        .unwrap());
        assert!(advance(&mut db, "room-a", &[opening], &bot.id, Stage::Seen, 23).unwrap());
        assert!(track(&mut db, "room-a", &answer, &bot, &human, None, 31).unwrap());
        assert!(read(&db, "room-a", &["active".into()]).unwrap().is_empty());
        let rows = read(&db, "room-a", &["message".into()]).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].target.kind, MessageKind::Response);
        assert_eq!(rows[0].participants[0].delivered_at, Some(31));
        assert_eq!(rows[1].target.kind, MessageKind::User);
        assert_eq!(rows[1].participants[0].seen_at, Some(23));
        db.execute("DELETE FROM conversations WHERE id='room-a'", [])
            .unwrap();
        let count: i64 = db
            .query_row("SELECT COUNT(*) FROM chat_message_receipts", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(count, 0);
    }
}
