-- Covering read indexes on live authoritative tables (zero duplicate live copy).
CREATE INDEX turns_metrics_created ON turns(created_at_ms, id);
CREATE INDEX routine_occurrences_metrics_time ON routine_occurrences(occurrence_ms, id);

-- Purged settled turns retained across purge::bot and purge::thread.
--    Fresh random id (zero deleted turn_id/routine_id).
--    surviving_bot is non-NULL ONLY while the speaking Bot still exists in bots.
--    surviving_thread is non-NULL ONLY while the conversation/Room still exists in threads.
--    Both are cleared to NULL atomically when their respective entity is purged.
CREATE TABLE metrics_retained_turns (
    id TEXT PRIMARY KEY,
    owner TEXT NOT NULL,
    workspace TEXT NOT NULL,
    surviving_bot TEXT,
    surviving_thread TEXT,
    created_at_ms INTEGER NOT NULL,
    turn_generation INTEGER NOT NULL CHECK (turn_generation > 0),
    outcome TEXT NOT NULL CHECK (outcome IN ('answered', 'stopped', 'failed')),
    work_source TEXT NOT NULL CHECK (work_source IN (
        'main_chat', 'side_chat', 'assigned_thread', 'room',
        'routine_scheduled', 'routine_manual'
    )),
    provider TEXT,
    account_kind TEXT NOT NULL CHECK (account_kind IN ('unknown', 'system_default', 'managed')),
    account_id TEXT,
    -- Sanitized provider-reported model (NULL if absent or excluded by the provider model allowlist).
    model TEXT,
    active_ms INTEGER,
    usage_reported INTEGER NOT NULL CHECK (usage_reported IN (0, 1)),
    total_tokens INTEGER,
    uncached_input_tokens INTEGER,
    cache_read_tokens INTEGER,
    cache_write_tokens INTEGER,
    output_non_reasoning_tokens INTEGER,
    reasoning_tokens INTEGER,
    unsplit_input_tokens INTEGER,
    unsplit_output_tokens INTEGER,
    cache_split_known INTEGER NOT NULL CHECK (cache_split_known IN (0, 1)),
    reasoning_split_known INTEGER NOT NULL CHECK (reasoning_split_known IN (0, 1)),
    api_duration_ms INTEGER,
    model_calls INTEGER,
    context_used INTEGER,
    context_size INTEGER,
    page_outputs INTEGER NOT NULL DEFAULT 0,
    tools_more INTEGER NOT NULL DEFAULT 0,
    questions_answered INTEGER NOT NULL DEFAULT 0,
    questions_cancelled INTEGER NOT NULL DEFAULT 0,
    operations_applied INTEGER NOT NULL DEFAULT 0,
    operations_refused INTEGER NOT NULL DEFAULT 0,
    operations_unresolved INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX metrics_retained_turns_ws
    ON metrics_retained_turns(owner, workspace, created_at_ms);
CREATE INDEX metrics_retained_turns_bot
    ON metrics_retained_turns(owner, workspace, surviving_bot, created_at_ms)
    WHERE surviving_bot IS NOT NULL;
CREATE INDEX metrics_retained_turns_thread
    ON metrics_retained_turns(owner, workspace, surviving_thread, created_at_ms)
    WHERE surviving_thread IS NOT NULL;

-- Closed ToolKind buckets aggregated per purged settled turn.
CREATE TABLE metrics_retained_turn_tools (
    retained_turn_id TEXT NOT NULL REFERENCES metrics_retained_turns(id) ON DELETE CASCADE,
    tool_kind TEXT NOT NULL CHECK (tool_kind IN (
        'command_execution', 'file_change', 'mcp_tool', 'dynamic_tool',
        'web_search', 'image_generation', 'other'
    )),
    calls INTEGER NOT NULL,
    succeeded INTEGER NOT NULL,
    duration_ms INTEGER NOT NULL,
    PRIMARY KEY (retained_turn_id, tool_kind)
);

-- Purged routine occurrences retained across routine/thread/bot purge.
CREATE TABLE metrics_retained_routine_runs (
    id TEXT PRIMARY KEY,
    owner TEXT NOT NULL,
    workspace TEXT NOT NULL,
    surviving_bot TEXT,
    occurrence_ms INTEGER NOT NULL,
    manual INTEGER NOT NULL CHECK (manual IN (0, 1)),
    state TEXT NOT NULL CHECK (state IN ('answered', 'failed', 'missed', 'skipped', 'cancelled'))
);
CREATE INDEX metrics_retained_routine_runs_ws
    ON metrics_retained_routine_runs(owner, workspace, occurrence_ms);
