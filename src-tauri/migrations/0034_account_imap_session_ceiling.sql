CREATE TABLE account_imap_session_ceilings (
    account_slot_id TEXT PRIMARY KEY NOT NULL REFERENCES account_slots(id) ON DELETE CASCADE,
    ceiling INTEGER NOT NULL,
    updated_at INTEGER NOT NULL DEFAULT 0
);

UPDATE schema_metadata SET value = '34' WHERE key = 'data_format_version';
