-- recents.db 1: what this device opened lately, for the launcher's Recent
-- list. A disposable cache: never synced, holds ids and never a title.

CREATE TABLE IF NOT EXISTS recent_items (
    id           INTEGER PRIMARY KEY,
    kind         TEXT NOT NULL CHECK (kind IN (
                     'document', 'canvas', 'task_list', 'task',
                     'chat', 'bot', 'shell', 'agent_terminal', 'settings'
                 )),
    profile_id   TEXT NOT NULL,
    workspace_id TEXT,
    target_id    TEXT NOT NULL,
    sub_id       TEXT,
    opened_at_ms INTEGER NOT NULL
);

CREATE UNIQUE INDEX IF NOT EXISTS recent_items_identity
    ON recent_items(kind, profile_id, COALESCE(workspace_id, ''), target_id, COALESCE(sub_id, ''));
CREATE INDEX IF NOT EXISTS recent_items_workspace_time
    ON recent_items(workspace_id, opened_at_ms DESC);
CREATE INDEX IF NOT EXISTS recent_items_profile_time
    ON recent_items(profile_id, opened_at_ms DESC);

-- The token a window compares for difference to learn that the list was
-- cleared while it was closed. One per profile: clearing one never touches
-- another's.
CREATE TABLE IF NOT EXISTS profile_state (
    profile_id    TEXT PRIMARY KEY,
    cleared_at_ms INTEGER NOT NULL
);
