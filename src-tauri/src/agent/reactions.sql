CREATE TABLE IF NOT EXISTS chat_reactions (
    conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
    turn_id TEXT NOT NULL,
    message_kind TEXT NOT NULL,
    message_id TEXT NOT NULL,
    actor_id TEXT NOT NULL,
    actor_name TEXT NOT NULL,
    emoji TEXT NOT NULL,
    PRIMARY KEY (conversation_id, turn_id, message_kind, message_id, actor_id, emoji)
);
