-- An account's contacts on the middle tier (`beta/contactsv3`, `docs/protocol/notification-settings.md`). The owner
-- follows the status of a contact's person while `tagged` is true (Teams' system tag `Tagged`). `id` is the contact's
-- id, one contact for each person and owner. Times are Unix seconds.
CREATE TABLE status_contacts (
    owner_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    id TEXT NOT NULL,
    person_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    tagged BOOLEAN NOT NULL,
    created_at BIGINT NOT NULL,
    PRIMARY KEY (owner_id, id)
);
CREATE UNIQUE INDEX status_contacts_person ON status_contacts (owner_id, person_id);
