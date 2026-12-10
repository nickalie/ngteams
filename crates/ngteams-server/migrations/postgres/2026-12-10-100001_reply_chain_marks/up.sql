-- Each account's own mark of a channel thread ("Mark as unread" in the thread): `chb` is the arrival before the
-- marked message, 0 once the mark ended.
CREATE TABLE reply_chain_marks (
    chat_id TEXT NOT NULL,
    user_id TEXT NOT NULL,
    root_id BIGINT NOT NULL,
    chb BIGINT NOT NULL,
    set_at BIGINT NOT NULL,
    PRIMARY KEY (chat_id, user_id, root_id)
);
