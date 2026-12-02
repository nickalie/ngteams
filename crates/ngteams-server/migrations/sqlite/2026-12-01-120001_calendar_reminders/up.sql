-- Each account's own reminder of an event, an occurrence or a series (Outlook's REST `PATCH api/v2.0/me/events/<id>`): it overrides
-- the reminder the event's fields give. A null minutes is a reminder turned off.
CREATE TABLE calendar_reminders (
    event_id TEXT NOT NULL,
    user_id TEXT NOT NULL,
    series_id TEXT,
    minutes BIGINT,
    PRIMARY KEY (event_id, user_id)
);
CREATE INDEX calendar_reminders_series ON calendar_reminders (series_id);
