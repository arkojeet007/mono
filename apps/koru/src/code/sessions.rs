// SPDX-License-Identifier: MPL-2.0

//! Discovery and caching of resumable sessions and conversations inside a
//! Koru Projects worktree.
//!
//! Combines:
//! - live Koru terminal sessions running in that worktree,
//! - non-empty Koru AI chats bound to that worktree, and
//! - external CLI sessions on disk in that worktree (Claude Code, Codex,
//!   Antigravity, and OpenCode), cached by file `(mtime, len)` and per worktree
//!   with structured timing logs under `koru::code_sessions`.

// A test build never reads the developer's home directory (see
// `discover_worktree_sessions`), so the readers below have no caller there.
// The ordinary build still reports any of them that goes unused.
#![cfg_attr(test, allow(dead_code))]

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use koru_ai_ui::ChatId;
use koru_git::{paths_equal, platform_case_insensitive};
use koru_session_profiles::{ProfileLabel, is_valid_resume_session_id};
use koru_session_protocol::SessionId;
use rusqlite::{Connection, OpenFlags};

/// Claude Code truncates encoded project bucket directory names beyond 200
/// characters to `<first 200 chars>-<hash>`.
const CLAUDE_BUCKET_NAME_MAX_LEN: usize = 200;

/// Maximum bytes scanned from the tail (and head fallback) of a Claude JSONL
/// transcript so multi-megabyte transcripts parse in sub-millisecond time.
const CLAUDE_SCAN_WINDOW_BYTES: u64 = 64 * 1024;

/// Where selecting a row in the worktree session picker navigates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorktreeSessionTarget {
    /// Focus or open an already-running Koru terminal session.
    LiveSession(SessionId),
    /// Focus or open an existing Koru AI chat tab.
    KoruChat(ChatId),
    /// Launch a Koru terminal resuming a specific external CLI session id.
    ExternalCli {
        profile: ProfileLabel,
        session_id: String,
        /// Exact agent config/home directory (`CODEX_HOME` / `CLAUDE_CONFIG_DIR`)
        /// where this session lives, so resuming finds it even if the host
        /// inherited a different profile env var.
        config_dir: Option<PathBuf>,
    },
}

/// One resumable session or conversation shown in the worktree session picker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorktreeSessionItem {
    pub title: String,
    /// Agent/provider id compatible with `draw_agent_mark` (e.g. `"agent-claude"`,
    /// `"agent-codex"`, `"agent-antigravity"`, `"agent-opencode"`, or `"terminal"`).
    pub provider_id: String,
    pub provider_label: String,
    pub surface_label: String,
    /// Display name of the account that owns this session (e.g. `"SL"` or
    /// `"Default"`), shown in the Ended row subtitle when the agent has more
    /// than one account.
    pub account_label: Option<String>,
    pub updated_at_ms: i64,
    pub is_live: bool,
    pub target: WorktreeSessionTarget,
}

/// One agent home directory to scan for external CLI sessions (either the
/// user's own System default / env-override home, or a Koru managed account).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentSessionSource {
    pub dir: PathBuf,
    /// Display name of the account owning this home when the agent has more
    /// than one account; `None` for single-account setups.
    pub account_label: Option<String>,
}

/// Snapshot of Koru-side chat metadata passed into the background discovery worker.
#[derive(Clone, Debug)]
pub struct KoruChatCandidate {
    pub id: ChatId,
    pub title: String,
    pub provider_id: String,
    pub updated_at_ms: i64,
    pub already_open: bool,
}

/// Timing breakdown recorded for one worktree session collection pass.
#[derive(Clone, Debug, Default)]
pub struct SessionDiscoveryStats {
    pub koru_chats_ms: f64,
    pub koru_chats_count: usize,
    pub claude_ms: f64,
    pub claude_count: usize,
    pub claude_cache_hits: usize,
    pub claude_files_parsed: usize,
    pub codex_ms: f64,
    pub codex_count: usize,
    pub antigravity_ms: f64,
    pub antigravity_count: usize,
    pub opencode_ms: f64,
    pub opencode_count: usize,
    pub total_ms: f64,
    pub total_count: usize,
}

#[derive(Clone)]
struct CachedClaudeTitle {
    mtime_ms: i64,
    file_len: u64,
    title: Option<String>,
}

#[derive(Clone)]
struct CachedCodexIndex {
    mtime_ms: i64,
    file_len: u64,
    names: HashMap<String, String>,
}

fn claude_title_cache() -> &'static Mutex<HashMap<PathBuf, CachedClaudeTitle>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, CachedClaudeTitle>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn codex_index_cache() -> &'static Mutex<HashMap<PathBuf, CachedCodexIndex>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, CachedCodexIndex>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Compare two filesystem paths for equality, stripping Windows verbatim `\\?\`
/// prefixes that external CLIs (such as Codex) record in their state databases.
pub fn same_worktree_path(a: &str, b: &str, case_insensitive: bool) -> bool {
    fn strip_verbatim(s: &str) -> &str {
        s.strip_prefix(r"\\?\")
            .or_else(|| s.strip_prefix("//?/"))
            .unwrap_or(s)
    }
    paths_equal(strip_verbatim(a), strip_verbatim(b), case_insensitive)
}

/// Convert a `file:///` URI (as stored in Antigravity's `workspace_uris`) to a
/// local path string.
pub fn file_uri_to_path(uri: &str) -> Option<String> {
    let rest = uri.strip_prefix("file://")?;
    let decoded = percent_decode(rest);
    // On Windows `file:///D:/foo` has a leading `/` before the drive letter.
    let bytes = decoded.as_bytes();
    if bytes.len() >= 3 && bytes[0] == b'/' && bytes[1].is_ascii_alphabetic() && bytes[2] == b':' {
        Some(decoded[1..].to_owned())
    } else {
        Some(decoded)
    }
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Encode a directory path the same way Claude Code names subdirectories under
/// `~/.claude/projects/` (each non-ASCII-alphanumeric character becomes `-`).
pub fn encode_claude_project_dir(worktree_path: &str) -> String {
    let trimmed = worktree_path
        .strip_prefix(r"\\?\")
        .or_else(|| worktree_path.strip_prefix("//?/"))
        .unwrap_or(worktree_path)
        .trim_end_matches(['/', '\\']);
    trimmed
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

/// Whether `bucket_name` matches `encoded_path`, including Claude Code's
/// `<first 200 chars>-<hash>` truncation for long paths.
pub fn is_claude_project_own_bucket(
    bucket_name: &str,
    encoded_path: &str,
    case_insensitive: bool,
) -> bool {
    let eq = |a: &str, b: &str| {
        if case_insensitive {
            a.eq_ignore_ascii_case(b)
        } else {
            a == b
        }
    };
    if eq(bucket_name, encoded_path) {
        return true;
    }
    if encoded_path.len() > CLAUDE_BUCKET_NAME_MAX_LEN {
        let prefix = format!("{}-", &encoded_path[..CLAUDE_BUCKET_NAME_MAX_LEN]);
        if case_insensitive {
            return bucket_name.len() >= prefix.len()
                && bucket_name[..prefix.len()].eq_ignore_ascii_case(&prefix);
        }
        return bucket_name.starts_with(&prefix);
    }
    false
}

/// Discover Claude Code CLI sessions under `<claude_dir>/projects/<encoded-cwd>/*.jsonl`.
/// Returns `(items, cache_hits, files_parsed)`.
pub fn discover_claude_sessions(
    claude_dir: &Path,
    worktree_path: &str,
    case_insensitive: bool,
) -> (Vec<WorktreeSessionItem>, usize, usize) {
    let projects_dir = claude_dir.join("projects");
    let Ok(entries) = std::fs::read_dir(&projects_dir) else {
        return (Vec::new(), 0, 0);
    };
    let expected = encode_claude_project_dir(worktree_path);
    let mut matching_dirs: Vec<PathBuf> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if is_claude_project_own_bucket(name, &expected, case_insensitive) {
            matching_dirs.push(path);
        }
    }
    if matching_dirs.is_empty() {
        return (Vec::new(), 0, 0);
    }

    let mut candidates: Vec<(PathBuf, i64, u64)> = Vec::new();
    for dir in matching_dirs {
        let Ok(files) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in files.flatten() {
            let path = entry.path();
            if !path.is_file() || path.extension().and_then(|e| e.to_str()) != Some("jsonl") {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let mtime_ms = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0);
            candidates.push((path, mtime_ms, meta.len()));
        }
    }
    candidates.sort_by(|a, b| b.1.cmp(&a.1));
    candidates.truncate(20);

    let mut out = Vec::new();
    let mut cache_hits = 0usize;
    let mut files_parsed = 0usize;
    for (path, mtime_ms, file_len) in candidates {
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if !is_valid_resume_session_id(stem) {
            continue;
        }
        let title = if let Ok(cache) = claude_title_cache().lock()
            && let Some(hit) = cache.get(&path)
            && hit.mtime_ms == mtime_ms
            && hit.file_len == file_len
        {
            cache_hits += 1;
            hit.title.clone()
        } else {
            files_parsed += 1;
            let parsed = read_claude_session_title(&path, file_len);
            if let Ok(mut cache) = claude_title_cache().lock() {
                cache.insert(
                    path.clone(),
                    CachedClaudeTitle {
                        mtime_ms,
                        file_len,
                        title: parsed.clone(),
                    },
                );
            }
            parsed
        };
        let Some(title) = title else {
            continue;
        };
        out.push(WorktreeSessionItem {
            title,
            provider_id: "agent-claude".to_owned(),
            provider_label: "Claude".to_owned(),
            surface_label: "CLI".to_owned(),
            account_label: None,
            updated_at_ms: mtime_ms,
            is_live: false,
            target: WorktreeSessionTarget::ExternalCli {
                profile: ProfileLabel::Claude,
                session_id: stem.to_owned(),
                config_dir: Some(claude_dir.to_path_buf()),
            },
        });
    }
    (out, cache_hits, files_parsed)
}

/// Fast title extraction for Claude JSONL transcripts: checks the tail window
/// first (where `custom-title`, `ai-title`, and `summary` records live), and
/// falls back to the head window for the first user prompt if needed.
fn read_claude_session_title(path: &Path, file_len: u64) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let mut custom_title: Option<String> = None;
    let mut ai_title: Option<String> = None;
    let mut summary: Option<String> = None;
    let mut first_user: Option<String> = None;

    // 1. Read the tail window first (bounded to CLAUDE_SCAN_WINDOW_BYTES).
    let tail_start = file_len.saturating_sub(CLAUDE_SCAN_WINDOW_BYTES);
    if tail_start > 0 {
        let _ = file.seek(SeekFrom::Start(tail_start));
    }
    let mut tail_buf = Vec::new();
    let _ = file
        .by_ref()
        .take(CLAUDE_SCAN_WINDOW_BYTES)
        .read_to_end(&mut tail_buf);
    let tail_text = String::from_utf8_lossy(&tail_buf);
    let tail_lines = tail_text.lines().skip(usize::from(tail_start > 0));
    scan_claude_lines(
        tail_lines,
        &mut custom_title,
        &mut ai_title,
        &mut summary,
        &mut first_user,
    );

    if let Some(title) = custom_title
        .clone()
        .or(ai_title.clone())
        .or(summary.clone())
    {
        return Some(title);
    }

    // 2. If the transcript is larger than the tail window and no title record
    // was found in the tail, check the head window for title or first user text.
    if tail_start > 0 && file.seek(SeekFrom::Start(0)).is_ok() {
        let mut head_buf = Vec::new();
        let _ = file
            .take(CLAUDE_SCAN_WINDOW_BYTES)
            .read_to_end(&mut head_buf);
        let head_text = String::from_utf8_lossy(&head_buf);
        scan_claude_lines(
            head_text.lines(),
            &mut custom_title,
            &mut ai_title,
            &mut summary,
            &mut first_user,
        );
    }

    custom_title.or(ai_title).or(summary).or(first_user)
}

fn scan_claude_lines<'a>(
    lines: impl Iterator<Item = &'a str>,
    custom_title: &mut Option<String>,
    ai_title: &mut Option<String>,
    summary: &mut Option<String>,
    first_user: &mut Option<String>,
) {
    for line in lines {
        if !line.starts_with('{') {
            continue;
        }
        let interesting = line.contains("\"custom-title\"")
            || line.contains("\"ai-title\"")
            || line.contains("\"summary\"")
            || (first_user.is_none()
                && (line.contains("\"type\":\"user\"") || line.contains("\"type\": \"user\"")));
        if !interesting {
            continue;
        }
        let Ok(val) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        match val.get("type").and_then(|v| v.as_str()) {
            Some("custom-title") => {
                if let Some(t) = val
                    .get("customTitle")
                    .or_else(|| val.get("title"))
                    .and_then(|v| v.as_str())
                    .and_then(clean_title_snippet)
                {
                    *custom_title = Some(t);
                }
            }
            Some("ai-title") => {
                if let Some(t) = val
                    .get("aiTitle")
                    .or_else(|| val.get("title"))
                    .and_then(|v| v.as_str())
                    .and_then(clean_title_snippet)
                {
                    *ai_title = Some(t);
                }
            }
            Some("summary") => {
                if let Some(t) = val
                    .get("summary")
                    .and_then(|v| v.as_str())
                    .and_then(clean_title_snippet)
                {
                    *summary = Some(t);
                }
            }
            Some("user") if first_user.is_none() => {
                if let Some(msg) =
                    extract_claude_user_text(&val).and_then(|s| clean_title_snippet(&s))
                {
                    *first_user = Some(msg);
                }
            }
            _ => {}
        }
    }
}

fn extract_claude_user_text(val: &serde_json::Value) -> Option<String> {
    let content = val.get("message")?.get("content")?;
    if let Some(text) = content.as_str() {
        return Some(text.to_owned());
    }
    if let Some(arr) = content.as_array() {
        for item in arr {
            if item.get("type").and_then(|v| v.as_str()) == Some("text")
                && let Some(text) = item.get("text").and_then(|v| v.as_str())
            {
                return Some(text.to_owned());
            }
        }
    }
    None
}

/// Discover Codex CLI sessions under `<codex_dir>/state_*.sqlite` (enriched with
/// cached `session_index.jsonl` thread names).
pub fn discover_codex_sessions(
    codex_dir: &Path,
    worktree_path: &str,
    case_insensitive: bool,
) -> Vec<WorktreeSessionItem> {
    let index_names = read_codex_session_index_cached(&codex_dir.join("session_index.jsonl"));
    let Some(db_path) = newest_codex_state_db(codex_dir) else {
        return Vec::new();
    };
    let Ok(conn) = open_readonly_sqlite(&db_path) else {
        return Vec::new();
    };
    let Ok(mut stmt) = conn.prepare(
        "SELECT id, title, cwd, updated_at FROM threads ORDER BY updated_at DESC LIMIT 500",
    ) else {
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, i64>(3)?,
        ))
    }) else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for row in rows.flatten() {
        let (id, raw_title, cwd, updated_at) = row;
        if !is_valid_resume_session_id(&id)
            || !same_worktree_path(&cwd, worktree_path, case_insensitive)
        {
            continue;
        }
        let title = index_names
            .get(&id)
            .and_then(|t| clean_title_snippet(t))
            .or_else(|| clean_title_snippet(&raw_title))
            .unwrap_or_else(|| "Codex session".to_owned());
        let updated_at_ms = normalize_epoch_ms(updated_at);
        out.push(WorktreeSessionItem {
            title,
            provider_id: "agent-codex".to_owned(),
            provider_label: "Codex".to_owned(),
            surface_label: "CLI".to_owned(),
            account_label: None,
            updated_at_ms,
            is_live: false,
            target: WorktreeSessionTarget::ExternalCli {
                profile: ProfileLabel::CodexCli,
                session_id: id,
                config_dir: Some(codex_dir.to_path_buf()),
            },
        });
        if out.len() >= 20 {
            break;
        }
    }
    out
}

fn newest_codex_state_db(codex_dir: &Path) -> Option<PathBuf> {
    let entries = std::fs::read_dir(codex_dir).ok()?;
    let mut best: Option<(u32, PathBuf)> = None;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if let Some(num_str) = name
            .strip_prefix("state_")
            .and_then(|s| s.strip_suffix(".sqlite"))
            && let Ok(num) = num_str.parse::<u32>()
            && best.as_ref().is_none_or(|(b, _)| num > *b)
        {
            best = Some((num, path));
        }
    }
    best.map(|(_, path)| path)
}

fn read_codex_session_index_cached(path: &Path) -> HashMap<String, String> {
    let Ok(meta) = std::fs::metadata(path) else {
        return HashMap::new();
    };
    let mtime_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let file_len = meta.len();

    if let Ok(guard) = codex_index_cache().lock()
        && let Some(cached) = guard.get(path)
        && cached.mtime_ms == mtime_ms
        && cached.file_len == file_len
    {
        return cached.names.clone();
    }

    let mut map = HashMap::new();
    if let Ok(text) = std::fs::read_to_string(path) {
        for line in text.lines() {
            let Ok(val) = serde_json::from_str::<serde_json::Value>(line) else {
                continue;
            };
            if let (Some(id), Some(name)) = (
                val.get("id").and_then(|v| v.as_str()),
                val.get("thread_name").and_then(|v| v.as_str()),
            ) && !name.trim().is_empty()
            {
                map.insert(id.to_owned(), name.to_owned());
            }
        }
    }
    if let Ok(mut guard) = codex_index_cache().lock() {
        guard.insert(
            path.to_path_buf(),
            CachedCodexIndex {
                mtime_ms,
                file_len,
                names: map.clone(),
            },
        );
    }
    map
}

/// Discover Antigravity (`agy`) CLI sessions under `<agy_dir>/conversation_summaries.db`.
pub fn discover_antigravity_sessions(
    agy_dir: &Path,
    worktree_path: &str,
    case_insensitive: bool,
) -> Vec<WorktreeSessionItem> {
    let db_path = agy_dir.join("conversation_summaries.db");
    if !db_path.is_file() {
        return Vec::new();
    }
    let Ok(conn) = open_readonly_sqlite(&db_path) else {
        return Vec::new();
    };
    let Ok(mut stmt) = conn.prepare(
        "SELECT conversation_id, title, preview, last_modified_time, workspace_uris
           FROM conversation_summaries
          ORDER BY last_modified_time DESC
          LIMIT 500",
    ) else {
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, String>(4)?,
        ))
    }) else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for row in rows.flatten() {
        let (id, raw_title, preview, modified_str, workspace_uris) = row;
        if !is_valid_resume_session_id(&id) {
            continue;
        }
        let matches = extract_uri_paths(&workspace_uris)
            .iter()
            .any(|p| same_worktree_path(p, worktree_path, case_insensitive));
        if !matches {
            continue;
        }
        let title = clean_title_snippet(&raw_title)
            .or_else(|| clean_title_snippet(&preview))
            .unwrap_or_else(|| "Antigravity session".to_owned());
        let updated_at_ms = parse_utc_timestamp_ms(&modified_str).unwrap_or(0);
        out.push(WorktreeSessionItem {
            title,
            provider_id: "agent-antigravity".to_owned(),
            provider_label: "Antigravity".to_owned(),
            surface_label: "CLI".to_owned(),
            account_label: None,
            updated_at_ms,
            is_live: false,
            target: WorktreeSessionTarget::ExternalCli {
                profile: ProfileLabel::Antigravity,
                session_id: id,
                config_dir: None,
            },
        });
        if out.len() >= 20 {
            break;
        }
    }
    out
}

/// Discover OpenCode CLI sessions under `<opencode_dir>/opencode.db` (`session_v2`
/// or legacy `session` table).
pub fn discover_opencode_sessions(
    opencode_dir: &Path,
    worktree_path: &str,
    case_insensitive: bool,
) -> Vec<WorktreeSessionItem> {
    let db_path = opencode_dir.join("opencode.db");
    if !db_path.is_file() {
        return Vec::new();
    }
    let Ok(conn) = open_readonly_sqlite(&db_path) else {
        return Vec::new();
    };
    let table = if sqlite_table_exists(&conn, "session_v2") {
        "session_v2"
    } else if sqlite_table_exists(&conn, "session") {
        "session"
    } else {
        return Vec::new();
    };
    if !sqlite_column_exists(&conn, table, "directory") {
        return Vec::new();
    }
    let title_col = if sqlite_column_exists(&conn, table, "title") {
        "COALESCE(title, '')"
    } else {
        "''"
    };
    let parent_filter = if sqlite_column_exists(&conn, table, "parent_id") {
        "AND parent_id IS NULL"
    } else {
        ""
    };
    let archived_filter = if sqlite_column_exists(&conn, table, "time_archived") {
        "AND time_archived IS NULL"
    } else {
        ""
    };
    let sql = format!(
        "SELECT id, {title_col}, directory, COALESCE(time_updated, time_created, 0)
           FROM {table}
          WHERE 1=1 {parent_filter} {archived_filter}
          ORDER BY COALESCE(time_updated, time_created, 0) DESC
          LIMIT 500"
    );
    let Ok(mut stmt) = conn.prepare(&sql) else {
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, i64>(3)?,
        ))
    }) else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for row in rows.flatten() {
        let (id, raw_title, dir, updated_at) = row;
        if !is_valid_resume_session_id(&id)
            || !same_worktree_path(&dir, worktree_path, case_insensitive)
        {
            continue;
        }
        let title =
            clean_title_snippet(&raw_title).unwrap_or_else(|| "OpenCode session".to_owned());
        out.push(WorktreeSessionItem {
            title,
            provider_id: "agent-opencode".to_owned(),
            provider_label: "OpenCode".to_owned(),
            surface_label: "CLI".to_owned(),
            account_label: None,
            updated_at_ms: normalize_epoch_ms(updated_at),
            is_live: false,
            target: WorktreeSessionTarget::ExternalCli {
                profile: ProfileLabel::OpenCode,
                session_id: id,
                config_dir: None,
            },
        });
        if out.len() >= 20 {
            break;
        }
    }
    out
}

fn sqlite_table_exists(conn: &Connection, table: &str) -> bool {
    conn.query_row(
        "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1 LIMIT 1",
        [table],
        |_| Ok(()),
    )
    .is_ok()
}

fn sqlite_column_exists(conn: &Connection, table: &str, column: &str) -> bool {
    let sql = format!("PRAGMA table_info({table})");
    let Ok(mut stmt) = conn.prepare(&sql) else {
        return false;
    };
    let Ok(rows) = stmt.query_map([], |row| row.get::<_, String>(1)) else {
        return false;
    };
    rows.flatten().any(|name| name == column)
}

fn extract_uri_paths(raw: &str) -> Vec<String> {
    if let Ok(list) = serde_json::from_str::<Vec<String>>(raw) {
        return list.iter().filter_map(|u| file_uri_to_path(u)).collect();
    }
    file_uri_to_path(raw.trim()).into_iter().collect()
}

fn open_readonly_sqlite(path: &Path) -> Result<Connection, rusqlite::Error> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    let _ = conn.busy_timeout(Duration::from_millis(150));
    let _ = conn.pragma_update(None, "query_only", true);
    Ok(conn)
}

fn normalize_epoch_ms(ts: i64) -> i64 {
    if ts > 0 && ts < 1_000_000_000_000 {
        ts.saturating_mul(1_000)
    } else {
        ts
    }
}

fn elapsed_ms(started: Instant) -> f64 {
    (started.elapsed().as_secs_f64() * 1000.0 * 100.0).round() / 100.0
}

/// Discover all resumable sessions for `worktree_path` (called on a background thread)
/// and log a per-source timing breakdown under `koru::code_sessions`.
///
/// Under `#[cfg(test)]`, skips reading the developer machine's home directory so
/// unit tests never touch host state.
pub fn discover_worktree_sessions(
    worktree_path: &str,
    live_sessions: Vec<WorktreeSessionItem>,
    koru_chats: Vec<KoruChatCandidate>,
    gateway: Option<koru_api_client::Client>,
) -> (Vec<WorktreeSessionItem>, SessionDiscoveryStats) {
    let total_started = Instant::now();
    let mut stats = SessionDiscoveryStats::default();
    let mut items = live_sessions;

    // 1. Koru AI chats (verified non-empty so ghost chats never appear).
    let koru_started = Instant::now();
    let before_koru = items.len();
    for chat in koru_chats {
        let non_empty = if chat.already_open {
            true
        } else if let Some(client) = gateway.as_ref() {
            match client.ai().read_chat(chat.id) {
                Ok(transcript) => !transcript.messages.is_empty(),
                Err(_) => false,
            }
        } else {
            false
        };
        if !non_empty {
            continue;
        }
        let provider_label = crate::code::agent_picker::friendly_agent_name(&chat.provider_id);
        let title =
            clean_title_snippet(&chat.title).unwrap_or_else(|| format!("{provider_label} chat"));
        items.push(WorktreeSessionItem {
            title,
            provider_id: chat.provider_id,
            provider_label,
            surface_label: "Koru Chat".to_owned(),
            account_label: None,
            updated_at_ms: chat.updated_at_ms,
            is_live: false,
            target: WorktreeSessionTarget::KoruChat(chat.id),
        });
    }
    stats.koru_chats_ms = elapsed_ms(koru_started);
    stats.koru_chats_count = items.len().saturating_sub(before_koru);

    // 2. External CLI sessions (Claude Code, Codex, Antigravity, OpenCode).
    if let Some(home) = user_home_dir() {
        let ci = platform_case_insensitive();
        #[cfg(not(test))]
        let accounts = crate::agent_accounts::accounts_handle();
        #[cfg(test)]
        let accounts = None;
        let lang = crate::format::lang();
        let default_fallback = koru_i18n::t(lang, koru_i18n::Key::AgentAccountSystemDefault);
        let unnamed_fallback = koru_i18n::t(lang, koru_i18n::Key::AgentAccountUnnamed);

        let claude_started = Instant::now();
        let claude_sources = collect_agent_session_sources(
            koru_agent_accounts::CLAUDE,
            std::env::var_os("CLAUDE_CONFIG_DIR")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from),
            home.join(".claude"),
            accounts.as_ref(),
            default_fallback,
            unnamed_fallback,
            ci,
        );
        let mut claude_items = Vec::new();
        let mut claude_hits = 0usize;
        let mut claude_parsed = 0usize;
        for source in &claude_sources {
            let (mut found, hits, parsed) =
                discover_claude_sessions(&source.dir, worktree_path, ci);
            for item in &mut found {
                item.account_label = source.account_label.clone();
            }
            claude_hits += hits;
            claude_parsed += parsed;
            claude_items.extend(found);
        }
        let claude_items = dedup_external_sessions(claude_items);
        stats.claude_ms = elapsed_ms(claude_started);
        stats.claude_count = claude_items.len();
        stats.claude_cache_hits = claude_hits;
        stats.claude_files_parsed = claude_parsed;
        items.extend(claude_items);

        let codex_started = Instant::now();
        let codex_sources = collect_agent_session_sources(
            koru_agent_accounts::CODEX,
            std::env::var_os("CODEX_HOME")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from),
            home.join(".codex"),
            accounts.as_ref(),
            default_fallback,
            unnamed_fallback,
            ci,
        );
        let mut codex_items = Vec::new();
        for source in &codex_sources {
            let mut found = discover_codex_sessions(&source.dir, worktree_path, ci);
            for item in &mut found {
                item.account_label = source.account_label.clone();
            }
            codex_items.extend(found);
        }
        let codex_items = dedup_external_sessions(codex_items);
        stats.codex_ms = elapsed_ms(codex_started);
        stats.codex_count = codex_items.len();
        items.extend(codex_items);

        let agy_started = Instant::now();
        let agy_dir = home.join(".gemini").join("antigravity-cli");
        let agy_items = discover_antigravity_sessions(&agy_dir, worktree_path, ci);
        stats.antigravity_ms = elapsed_ms(agy_started);
        stats.antigravity_count = agy_items.len();
        items.extend(agy_items);

        let opencode_started = Instant::now();
        let opencode_dir = std::env::var_os("XDG_DATA_HOME")
            .filter(|v| !v.is_empty())
            .map(|d| PathBuf::from(d).join("opencode"))
            .unwrap_or_else(|| home.join(".local").join("share").join("opencode"));
        let opencode_items = discover_opencode_sessions(&opencode_dir, worktree_path, ci);
        stats.opencode_ms = elapsed_ms(opencode_started);
        stats.opencode_count = opencode_items.len();
        items.extend(opencode_items);
    }

    // Live Koru sessions lead, then everything else sorted newest-first.
    items.sort_by(|a, b| {
        b.is_live
            .cmp(&a.is_live)
            .then_with(|| b.updated_at_ms.cmp(&a.updated_at_ms))
            .then_with(|| a.title.cmp(&b.title))
    });
    stats.total_ms = elapsed_ms(total_started);
    stats.total_count = items.len();

    tracing::info!(
        target: "koru::code_sessions",
        worktree = %worktree_path,
        total_ms = stats.total_ms,
        total_count = stats.total_count,
        koru_chats_ms = stats.koru_chats_ms,
        koru_chats_count = stats.koru_chats_count,
        claude_ms = stats.claude_ms,
        claude_count = stats.claude_count,
        claude_cache_hits = stats.claude_cache_hits,
        claude_files_parsed = stats.claude_files_parsed,
        codex_ms = stats.codex_ms,
        codex_count = stats.codex_count,
        antigravity_ms = stats.antigravity_ms,
        antigravity_count = stats.antigravity_count,
        opencode_ms = stats.opencode_ms,
        opencode_count = stats.opencode_count,
        "worktree session discovery completed"
    );

    (items, stats)
}

/// Build deduplicated CLI session sources for an agent `kind` (`"claude"` or
/// `"codex"`), covering:
/// - any env-var override (`CLAUDE_CONFIG_DIR` / `CODEX_HOME`),
/// - the CLI's built-in default home (`~/.claude` / `~/.codex`), and
/// - every usable or expired Koru managed account in `accounts` (`Ready` or
///   `NeedsSignIn`, skipping accounts still signing in or being removed).
///
/// Attaches `account_label` to each source when more than one account home
/// exists for `kind`, and leaves it `None` for single-account setups.
pub fn collect_agent_session_sources(
    kind: &str,
    env_override: Option<PathBuf>,
    builtin_default: PathBuf,
    accounts: Option<&koru_agent_accounts::Accounts>,
    default_fallback_label: &str,
    unnamed_fallback_label: &str,
    case_insensitive: bool,
) -> Vec<AgentSessionSource> {
    let registry = accounts.map(koru_agent_accounts::Accounts::read);
    let managed: Vec<(PathBuf, String)> = match (accounts, registry.as_ref()) {
        (Some(accounts), Some(reg)) => reg
            .of_kind(kind)
            .filter(|account| {
                matches!(
                    account.state,
                    koru_agent_accounts::State::Ready | koru_agent_accounts::State::NeedsSignIn
                )
            })
            .map(|account| {
                let label = account
                    .display_name()
                    .unwrap_or_else(|| unnamed_fallback_label.to_owned());
                (accounts.home(kind, &account.id), label)
            })
            .collect(),
        _ => Vec::new(),
    };
    let default_label = registry
        .as_ref()
        .and_then(|reg| reg.default_name(kind))
        .filter(|name| !name.trim().is_empty())
        .unwrap_or(default_fallback_label)
        .to_owned();

    let mut raw: Vec<(PathBuf, String)> = Vec::new();
    let mut push_unique = |dir: PathBuf, label: String| {
        let already_present = raw.iter().any(|(existing, _)| {
            same_worktree_path(
                &existing.to_string_lossy(),
                &dir.to_string_lossy(),
                case_insensitive,
            )
        });
        if !already_present {
            raw.push((dir, label));
        }
    };
    if let Some(env_dir) = env_override {
        let label = managed
            .iter()
            .find(|(m_dir, _)| {
                same_worktree_path(
                    &m_dir.to_string_lossy(),
                    &env_dir.to_string_lossy(),
                    case_insensitive,
                )
            })
            .map(|(_, l)| l.clone())
            .unwrap_or_else(|| default_label.clone());
        push_unique(env_dir, label);
    }
    push_unique(builtin_default, default_label);
    for (dir, label) in managed {
        push_unique(dir, label);
    }

    let show_labels = raw.len() > 1;
    raw.into_iter()
        .map(|(dir, label)| AgentSessionSource {
            dir,
            account_label: show_labels.then_some(label),
        })
        .collect()
}

/// Return unique directories covering both an optional env override (e.g.
/// `CODEX_HOME`, `CLAUDE_CONFIG_DIR`) and the default home directory (`~/.codex`,
/// `~/.claude`) so sessions stored in either place are always found.
pub fn unique_agent_dirs(
    env_override: Option<PathBuf>,
    default_dir: PathBuf,
    case_insensitive: bool,
) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(env_dir) = env_override {
        dirs.push(env_dir);
    }
    let already_present = dirs.iter().any(|existing| {
        same_worktree_path(
            &existing.to_string_lossy(),
            &default_dir.to_string_lossy(),
            case_insensitive,
        )
    });
    if !already_present {
        dirs.push(default_dir);
    }
    dirs
}

/// Deduplicate external CLI sessions by `(provider_id, session_id)`, keeping the
/// most recently updated entry.
pub fn dedup_external_sessions(items: Vec<WorktreeSessionItem>) -> Vec<WorktreeSessionItem> {
    let mut by_key: HashMap<(String, String), WorktreeSessionItem> = HashMap::new();
    let mut other = Vec::new();
    for item in items {
        match &item.target {
            WorktreeSessionTarget::ExternalCli { session_id, .. } => {
                let key = (item.provider_id.clone(), session_id.clone());
                match by_key.get(&key) {
                    Some(existing) if existing.updated_at_ms >= item.updated_at_ms => {}
                    _ => {
                        by_key.insert(key, item);
                    }
                }
            }
            _ => other.push(item),
        }
    }
    other.extend(by_key.into_values());
    other
}

/// Filter out sessions that are already running or open in Koru so the picker
/// only lists conversations the user can resume or open fresh.
pub fn filter_running_in_koru(
    items: Vec<WorktreeSessionItem>,
    open_chats: &std::collections::HashSet<ChatId>,
    running_external: &[(ProfileLabel, String)],
) -> Vec<WorktreeSessionItem> {
    items
        .into_iter()
        .filter(|item| match &item.target {
            WorktreeSessionTarget::LiveSession(_) => false,
            WorktreeSessionTarget::KoruChat(chat_id) => !open_chats.contains(chat_id),
            WorktreeSessionTarget::ExternalCli {
                profile,
                session_id,
                ..
            } => !running_external
                .iter()
                .any(|(p, id)| p == profile && id == session_id),
        })
        .collect()
}

// Keep discovery type-checked in tests without opening the developer's files.
#[cfg(test)]
fn user_home_dir() -> Option<PathBuf> {
    None
}

#[cfg(not(test))]
fn user_home_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("USERPROFILE").map(PathBuf::from)
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("HOME").map(PathBuf::from)
    }
}

fn clean_title_snippet(raw: &str) -> Option<String> {
    let line = raw.lines().map(str::trim).find(|l| {
        !l.is_empty() && !l.starts_with("<command-") && !l.starts_with("<local-command")
    })?;
    let collapsed: String = line.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return None;
    }
    let mut out = String::new();
    for (i, ch) in collapsed.chars().enumerate() {
        if i >= 96 {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    Some(out)
}

/// Format an epoch-millisecond timestamp relative to `now_ms`.
pub fn format_relative_time(updated_at_ms: i64, now_ms: i64) -> String {
    if updated_at_ms <= 0 {
        return String::new();
    }
    let secs = now_ms.saturating_sub(updated_at_ms).max(0) / 1_000;
    match secs {
        0..=59 => "just now".to_owned(),
        60..=3_599 => format!("{}m ago", secs / 60),
        3_600..=86_399 => format!("{}h ago", secs / 3_600),
        _ => format!("{}d ago", secs / 86_400),
    }
}

pub fn now_epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Parse an ISO-8601 / SQLite UTC timestamp (`YYYY-MM-DD[ T]HH:MM:SS...`) into epoch ms.
fn parse_utc_timestamp_ms(s: &str) -> Option<i64> {
    let bytes = s.as_bytes();
    if bytes.len() < 19 {
        return None;
    }
    let year: i64 = s.get(0..4)?.parse().ok()?;
    let month: i64 = s.get(5..7)?.parse().ok()?;
    let day: i64 = s.get(8..10)?.parse().ok()?;
    let hour: i64 = s.get(11..13)?.parse().ok()?;
    let min: i64 = s.get(14..16)?.parse().ok()?;
    let sec: i64 = s.get(17..19)?.parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let days = days_from_civil(year, month, day);
    let total_secs = days
        .checked_mul(86_400)?
        .checked_add(hour * 3_600 + min * 60 + sec)?;
    total_secs.checked_mul(1_000)
}

/// Howard Hinnant's civil-from-days inverse: days since 1970-01-01.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = year - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}
