-- 1. Room floor, durable workspace ownership, claim-time hop budget, and removed-speaker provenance
CREATE TABLE room_floor (
    thread TEXT PRIMARY KEY REFERENCES threads(id),
    owner TEXT NOT NULL,                 -- preserves thread ownership if the last bot is deleted (Q1)
    workspace_id TEXT NOT NULL,          -- preserves workspace discovery independently of surviving bots (T3.3)
    lead_bot TEXT REFERENCES bots(id),   -- NULL if lead was permanently deleted; person must set new lead or @mention
    last_active_bot TEXT REFERENCES bots(id),
    hop_count INTEGER NOT NULL DEFAULT 0 CHECK (hop_count >= 0), -- autonomous tier-1 turns claimed since last Send/ContinueRoom
    hop_limit INTEGER NOT NULL DEFAULT 4 CHECK (hop_limit > 0),
    paused_reason TEXT CHECK (paused_reason IS NULL OR paused_reason IN ('hop_limit')),
    removed_participants_json BLOB NOT NULL DEFAULT x'5b5d', -- JSON array of { bot_id, name, avatar } for deleted speakers (T3.3)
    updated_at_ms INTEGER NOT NULL
);
CREATE INDEX room_floor_workspace
    ON room_floor(owner, workspace_id, updated_at_ms DESC, thread);

-- 2. Explicit priority tier and recipient mention order on the single durable inbox.
ALTER TABLE inbox ADD COLUMN priority INTEGER NOT NULL DEFAULT 0 CHECK (priority IN (0, 1, 2));
ALTER TABLE inbox ADD COLUMN recipient_ordinal INTEGER NOT NULL DEFAULT 0 CHECK (recipient_ordinal >= 0);

-- 3. Rebuild threads with nullable bot (exact 001_engine.sql constraints, indexes, and trigger preserved;
--    executed under koru-sqlite's opt-in rebuild_tables contract: foreign_keys=OFF outside BEGIN IMMEDIATE,
--    mandatory inspected foreign_key_check before user_version commit, unconditional foreign_keys=ON afterward).
DROP TRIGGER message_thread_recency;

CREATE TABLE threads_new (
    id TEXT PRIMARY KEY,
    bot TEXT REFERENCES bots(id),
    kind TEXT NOT NULL CHECK (kind IN ('main', 'conversation', 'routine', 'between_bots', 'branch')),
    title TEXT NOT NULL,
    revision INTEGER NOT NULL DEFAULT 1 CHECK (revision > 0),
    created_at_ms INTEGER NOT NULL DEFAULT 0,
    updated_at_ms INTEGER NOT NULL DEFAULT 0,
    capacity_wait_notified INTEGER NOT NULL DEFAULT 0 CHECK (capacity_wait_notified IN (0, 1)),
    lifecycle TEXT NOT NULL CHECK (lifecycle IN ('active', 'archived', 'trashed')),
    origin_thread TEXT REFERENCES threads(id),
    origin_message TEXT,
    lifecycle_holder BLOB,
    CHECK ((origin_thread IS NULL) = (origin_message IS NULL)),
    CHECK (kind = 'conversation' OR bot IS NOT NULL)
);

INSERT INTO threads_new (
    id, bot, kind, title, revision, created_at_ms, updated_at_ms,
    capacity_wait_notified, lifecycle, origin_thread, origin_message, lifecycle_holder
)
SELECT
    id, bot, kind, title, revision, created_at_ms, updated_at_ms,
    capacity_wait_notified, lifecycle, origin_thread, origin_message, lifecycle_holder
FROM threads;

DROP TABLE threads;
ALTER TABLE threads_new RENAME TO threads;

CREATE UNIQUE INDEX one_main_thread ON threads(bot) WHERE kind = 'main';
CREATE INDEX threads_roster ON threads(bot, lifecycle, id);
CREATE INDEX threads_conversations
    ON threads(bot, lifecycle, (kind = 'main') DESC, updated_at_ms DESC, id);

CREATE TRIGGER message_thread_recency AFTER INSERT ON messages BEGIN
    UPDATE threads SET updated_at_ms = MAX(updated_at_ms, NEW.accepted_at_ms) WHERE id = NEW.thread;
END;
