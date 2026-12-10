-- Schema 32: a conversation's writes on a message (edits, deletes, reactions, link preview removals), sent ones too:
-- a newer one makes an older unsent one on the same message out of date. `IF NOT EXISTS`, as a test that moves a store
-- back to an older schema keeps this index.
CREATE INDEX IF NOT EXISTS outbox_message_writes_by_conversation ON outbox (conversation_id, id)
    WHERE kind IN ('edit', 'delete', 'add_reaction', 'remove_reaction', 'remove_link_preview');
