-- Schema 31: whether the account muted a chat (the conversation's own property `alerts`, `"false"` while muted): a
-- row per stored chat the list or a push gave its alerts for. Rows go with their conversation. `IF NOT EXISTS`, as a test that moves a
-- store back to an older schema keeps this table.
CREATE TABLE IF NOT EXISTS chat_alerts (
    conversation_id TEXT PRIMARY KEY REFERENCES conversations (id) ON DELETE CASCADE,
    muted INTEGER NOT NULL CHECK (muted IN (0, 1))
) STRICT;

-- The stored conversations say nothing of their alerts, and the list's sync link names only the ones changed since:
-- the list is read whole again.
DELETE FROM conversation_list_sync;
