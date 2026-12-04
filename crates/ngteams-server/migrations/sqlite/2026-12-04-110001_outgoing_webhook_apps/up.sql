-- A webhook is now a team app definition, as in Teams: its picture is an AMS image URL (`picture_url`), and the
-- interceptor bot that Teams puts on a team before its first webhook has a row per team.
ALTER TABLE outgoing_webhooks ADD COLUMN picture_url TEXT;

CREATE TABLE outgoing_webhook_interceptors (
    team_id TEXT PRIMARY KEY NOT NULL REFERENCES teams (id) ON DELETE CASCADE,
    added_by TEXT NOT NULL,
    added_at BIGINT NOT NULL
);
