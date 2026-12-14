-- 1. Entity origin, trigger snapshot, supplied context list, draft state, and Store-ordered link projection.
CREATE TABLE thread_assignments (
    thread TEXT PRIMARY KEY REFERENCES threads(id),
    owner TEXT NOT NULL,
    entity_kind TEXT NOT NULL,           -- 'paragraph' | 'task' | 'document' | future ('email', 'image', ...)
    workspace_id TEXT NOT NULL,
    document_id TEXT,                    -- NULL allowed for future non-document entities
    node_id TEXT,                        -- NULL for whole-document or non-node entities
    title_snapshot TEXT NOT NULL,        -- e.g. 'CFO' or 'Specs'
    excerpt_snapshot TEXT NOT NULL,      -- quoted trigger text at assignment time (bounded 4 KiB)
    supplied_context_json BLOB NOT NULL, -- JSON array of { workspace_id, document_id, title } pre-supplied at Assign
    draft INTEGER NOT NULL DEFAULT 0 CHECK (draft IN (0, 1)), -- 1 = PrepareAssignment pre-Assign staging only
    link_state TEXT NOT NULL DEFAULT 'pending'
        CHECK (link_state IN ('pending', 'linked', 'unlinked')),
    link_seq INTEGER NOT NULL DEFAULT 0 CHECK (link_seq >= 0),     -- engine-serialized monotonic counter
    link_doc_rev INTEGER NOT NULL DEFAULT 0 CHECK (link_doc_rev >= 0), -- highest accepted Store journal seq (always advances!)
    link_observed_present INTEGER CHECK (link_observed_present IS NULL OR link_observed_present IN (0, 1)), -- presence at link_doc_rev
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL,
    CHECK ((link_doc_rev = 0) = (link_observed_present IS NULL))
);
CREATE INDEX thread_assignments_owner
    ON thread_assignments(owner, draft, updated_at_ms DESC, thread);
CREATE INDEX thread_assignments_entity
    ON thread_assignments(workspace_id, document_id, node_id);

-- 2. Trusted, deduplicated current thread-level deliverable projection covering workspace pages
--    and gateway-bound non-page files/images. (Immutable Routine occurrence attribution reads the
--    existing causal outputs/operations/deliveries + setup_note ledger; see §5.3.4 & §7.2.)
CREATE TABLE thread_artifacts (
    id TEXT PRIMARY KEY,
    thread TEXT NOT NULL REFERENCES threads(id),
    owner TEXT NOT NULL,
    bot TEXT REFERENCES bots(id),        -- nullable so retained between_bots (M1) and Room (M4) artifacts survive bot purge
    bot_name_snapshot TEXT NOT NULL,     -- honest provenance even if bot is later permanently deleted
    kind TEXT NOT NULL CHECK (kind IN ('document', 'file', 'image')),
    stable_key TEXT NOT NULL,            -- 'doc:<workspace_id>:<document_id>' or 'att:<attachment_id>'
    workspace_id TEXT,                   -- set for kind='document'
    document_id TEXT,                    -- set for kind='document'
    attachment_id TEXT,                  -- set for kind IN ('file','image'), bound via attachments.rs
    evidence_message_id TEXT REFERENCES messages(id), -- setup_note message binding kind IN ('file','image')
    operation_id TEXT,                   -- latest operation_id when derived from operations/outputs.rs
    title_snapshot TEXT NOT NULL,        -- sanitized file_name or document title snapshot ('' if unavailable; UI falls back)
    mime_type TEXT,                      -- set for kind IN ('file','image')
    content_blake3 TEXT,                 -- 64-hex verified digest for kind IN ('file','image')
    byte_count INTEGER,                  -- verified size for kind IN ('file','image')
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL,
    UNIQUE (thread, stable_key)
);
CREATE INDEX thread_artifacts_thread
    ON thread_artifacts(thread, updated_at_ms DESC, id DESC);

-- 3. Deterministic backfill of pre-M1 verified page/table/task outputs using the exact columns of
--    001_engine.sql (outputs.id, message, operation, scope, bot, thread, kind, reference BLOB) and
--    NativeResultReference JSON ($.workspace, $.document, $.title, $.confirmed_at_ms).
--    Newest output per (thread, workspace, document) wins via ORDER BY + INSERT OR IGNORE.
--    If a historical row had an empty or missing $.title, title_snapshot stores '' and the UI
--    resolves live title via local Manifest::title_of with localized "Untitled document" fallback.
--    Unrecorded legacy local files are deliberately not invented.
INSERT OR IGNORE INTO thread_artifacts (
    id, thread, owner, bot, bot_name_snapshot, kind, stable_key,
    workspace_id, document_id, operation_id, title_snapshot, created_at_ms, updated_at_ms
)
SELECT
    o.id,
    o.thread,
    b.owner,
    o.bot,
    b.name,
    'document',
    'doc:' || json_extract(CAST(o.reference AS TEXT), '$.workspace')
        || ':' || json_extract(CAST(o.reference AS TEXT), '$.document'),
    json_extract(CAST(o.reference AS TEXT), '$.workspace'),
    json_extract(CAST(o.reference AS TEXT), '$.document'),
    o.operation,
    COALESCE(TRIM(json_extract(CAST(o.reference AS TEXT), '$.title')), ''),
    COALESCE(CAST(json_extract(CAST(o.reference AS TEXT), '$.confirmed_at_ms') AS INTEGER), m.accepted_at_ms),
    COALESCE(CAST(json_extract(CAST(o.reference AS TEXT), '$.confirmed_at_ms') AS INTEGER), m.accepted_at_ms)
FROM outputs o
JOIN bots b ON b.id = o.bot
JOIN messages m ON m.id = o.message
WHERE o.kind IN ('page', 'table', 'task')
  AND json_extract(CAST(o.reference AS TEXT), '$.workspace') IS NOT NULL
  AND json_extract(CAST(o.reference AS TEXT), '$.document') IS NOT NULL
ORDER BY
    COALESCE(CAST(json_extract(CAST(o.reference AS TEXT), '$.confirmed_at_ms') AS INTEGER), m.accepted_at_ms) DESC,
    o.id DESC;
