-- A standard channel's email address (`beta/channels/<channel>/email`) and who may send to it: `senders` is
-- `anyone`, `members` or `domains`, and `domains` the JSON array of allowed domains (empty unless `domains`). The
-- server takes no mail, so the address is only shown and copied.
CREATE TABLE channel_emails (
    channel_id TEXT PRIMARY KEY NOT NULL REFERENCES chats (id) ON DELETE CASCADE,
    address TEXT NOT NULL,
    senders TEXT NOT NULL,
    domains TEXT NOT NULL
);
