CREATE TABLE IF NOT EXISTS chat_message_targets (
    conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
    origin TEXT NOT NULL,
    message_id TEXT NOT NULL,
    turn_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    sender_id TEXT NOT NULL,
    sender_name TEXT NOT NULL,
    recipient_id TEXT NOT NULL,
    recipient_name TEXT NOT NULL,
    PRIMARY KEY (conversation_id, origin, message_id),
    UNIQUE (conversation_id, turn_id, kind, message_id),
    CHECK ((origin = 'human' AND kind IN ('user', 'correction'))
        OR (origin = 'group' AND kind = 'group')
        OR (origin = 'response' AND kind = 'response'))
);

CREATE TABLE IF NOT EXISTS chat_message_receipts (
    conversation_id TEXT NOT NULL,
    origin TEXT NOT NULL,
    message_id TEXT NOT NULL,
    participant_id TEXT NOT NULL,
    participant_name TEXT NOT NULL,
    delivered_at INTEGER CHECK (delivered_at >= 0),
    seen_at INTEGER CHECK (seen_at IS NULL OR (delivered_at IS NOT NULL AND seen_at >= delivered_at)),
    unavailable_at INTEGER CHECK (unavailable_at IS NULL OR (delivered_at IS NULL AND unavailable_at >= 0)),
    PRIMARY KEY (conversation_id, origin, message_id, participant_id),
    FOREIGN KEY (conversation_id, origin, message_id)
        REFERENCES chat_message_targets(conversation_id, origin, message_id) ON DELETE CASCADE
);
