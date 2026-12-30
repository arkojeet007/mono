// SPDX-License-Identifier: MPL-2.0
//! Portable Routine snapshot, restore, zlib packing, and durable `Handoff`
//! state machine over `engine.db` (schema v10) and `<root>/bots/handoffs/`.
//! Port of `routine_transfer.py` — zero SQL or credentials accepted from peers.

use super::protocol::{
    ActiveTicket, atomic_write, canonical_json_bytes, is_lower_hex, json_fingerprint,
    read_optional_bounded, sha256_bytes, sha256_hex,
};
use base64::Engine as _;
use flate2::{Compression, Decompress, FlushDecompress, Status, write::ZlibEncoder};
use rusqlite::{
    Connection, OpenFlags, Transaction, TransactionBehavior, params_from_iter,
    types::{Value as SqlValue, ValueRef},
};
use serde_json::{Map, Value, json};
use std::{
    collections::{HashMap, HashSet},
    future::Future,
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

pub const LIMIT: usize = 32 * 1024 * 1024;
pub const CHUNK: usize = 45_000;
const MAX_HANDOFF_RECORD_BYTES: usize = 4096;

const DEFINITION_BASE: &[&str] = &[
    "id",
    "thread",
    "created_by",
    "revision",
    "grant_revision",
    "name",
    "objective",
    "recurrence",
    "enabled",
    "first_enabled_at_ms",
    "effective_at_ms",
    "observed_through_ms",
    "next_due_ms",
    "created_at_ms",
    "updated_at_ms",
    "deleted_at_ms",
];

const RUN_FIELDS: &[&str] = &[
    "id",
    "definition_revision",
    "occurrence_ms",
    "manual",
    "state",
    "reason",
    "message",
    "reply",
    "card",
    "deadline_ms",
    "recorded_at_ms",
    "updated_at_ms",
    "review",
    "reviewed_at_ms",
];

const MESSAGE_FIELDS: &[&str] = &[
    "id",
    "sequence",
    "sender",
    "kind",
    "payload",
    "state",
    "accepted_at_ms",
];

const TURN_FIELDS: &[&str] = &[
    "id",
    "reply_message",
    "state",
    "generation",
    "stopped",
    "details",
    "created_at_ms",
];

const REASONING_VALUES: &[&str] = &[
    "off", "on", "minimal", "low", "medium", "high", "xhigh", "max",
];

fn err(msg: &'static str) -> String {
    msg.to_owned()
}

fn check(ok: bool) -> Result<(), String> {
    if ok {
        Ok(())
    } else {
        Err(err("Invalid or conflicting Routine transfer"))
    }
}

pub fn valid_uid(value: &str) -> Result<String, String> {
    let parsed =
        Uuid::parse_str(value).map_err(|_| err("Invalid or conflicting Routine transfer"))?;
    check(!parsed.is_nil() && parsed.to_string() == value)?;
    Ok(value.to_owned())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scope {
    pub owner: String,
    pub workspace: String,
    pub bot: String,
    pub provider: String,
}

impl Scope {
    pub fn from_parts(
        owner: &str,
        workspace: &str,
        bot: &str,
        provider: &str,
    ) -> Result<Self, String> {
        Ok(Self {
            owner: valid_uid(owner)?,
            workspace: valid_uid(workspace)?,
            bot: valid_uid(bot)?,
            provider: provider.to_owned(),
        })
    }

    pub fn from_json(value: &Value) -> Result<Self, String> {
        let arr = value.as_array().ok_or_else(|| err("Invalid scope"))?;
        check(arr.len() == 4)?;
        let owner = arr[0].as_str().ok_or_else(|| err("Invalid scope"))?;
        let workspace = arr[1].as_str().ok_or_else(|| err("Invalid scope"))?;
        let bot = arr[2].as_str().ok_or_else(|| err("Invalid scope"))?;
        let provider = arr[3].as_str().ok_or_else(|| err("Invalid scope"))?;
        Self::from_parts(owner, workspace, bot, provider)
    }

    pub fn to_json(&self) -> Value {
        json!([self.owner, self.workspace, self.bot, self.provider])
    }
}

/// Compress a JSON snapshot into a standard zlib stream (level 3) bounded to
/// `LIMIT` uncompressed bytes.
pub fn pack(data: &Value) -> Result<Vec<u8>, String> {
    let raw = canonical_json_bytes(data)?;
    check(raw.len() <= LIMIT)?;
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::new(3));
    encoder
        .write_all(&raw)
        .map_err(|_| err("Routine pack write failed"))?;
    encoder
        .finish()
        .map_err(|_| err("Routine pack finish failed"))
}

/// Decompress a bounded zlib stream with strict EOF and zero trailing bytes.
pub fn unpack(data: &[u8]) -> Result<Value, String> {
    let mut decompress = Decompress::new(true);
    let mut raw = Vec::new();
    let mut chunk = [0u8; 16384];
    let mut in_pos = 0usize;
    loop {
        let before_in = decompress.total_in() as usize;
        let before_out = decompress.total_out() as usize;
        let status = decompress
            .decompress(&data[in_pos..], &mut chunk, FlushDecompress::Finish)
            .map_err(|_| err("Invalid zlib Routine stream"))?;
        let consumed = (decompress.total_in() as usize).saturating_sub(before_in);
        let produced = (decompress.total_out() as usize).saturating_sub(before_out);
        in_pos += consumed;
        if raw.len().saturating_add(produced) > LIMIT {
            return Err(err("Routine payload exceeded size limit"));
        }
        raw.extend_from_slice(&chunk[..produced]);
        match status {
            Status::StreamEnd => break,
            Status::Ok | Status::BufError => {
                if consumed == 0 && produced == 0 {
                    return Err(err("Truncated zlib Routine stream"));
                }
            }
        }
    }
    check(in_pos == data.len())?;
    serde_json::from_slice(&raw).map_err(|_| err("Invalid Routine JSON"))
}

pub fn open_rw(path: &Path) -> Result<Connection, String> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|_| err("Failed to open engine.db rw"))?;
    conn.busy_timeout(Duration::from_secs(3))
        .map_err(|_| err("busy_timeout failed"))?;
    conn.execute_batch("PRAGMA foreign_keys = ON; PRAGMA synchronous = FULL;")
        .map_err(|_| err("PRAGMA failed"))?;
    Ok(conn)
}

pub fn open_ro(path: &Path) -> Result<Connection, String> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|_| err("Failed to open engine.db ro"))?;
    conn.busy_timeout(Duration::from_secs(1))
        .map_err(|_| err("busy_timeout failed"))?;
    Ok(conn)
}

pub fn with_immediate_tx<T>(
    path: &Path,
    f: impl FnOnce(&Transaction<'_>) -> Result<T, String>,
) -> Result<T, String> {
    let mut conn = open_rw(path)?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|_| err("BEGIN IMMEDIATE failed"))?;
    let out = f(&tx)?;
    tx.commit().map_err(|_| err("COMMIT failed"))?;
    Ok(out)
}

fn sql_json_column(value: ValueRef<'_>) -> Result<Value, String> {
    match value {
        ValueRef::Blob(bytes) => {
            serde_json::from_slice(bytes).map_err(|_| err("Invalid JSON blob"))
        }
        ValueRef::Text(bytes) => {
            serde_json::from_slice(bytes).map_err(|_| err("Invalid JSON text"))
        }
        _ => Err(err("Expected JSON column")),
    }
}

fn sql_to_json(value: ValueRef<'_>) -> Result<Value, String> {
    match value {
        ValueRef::Null => Ok(Value::Null),
        ValueRef::Integer(i) => Ok(Value::Number(i.into())),
        ValueRef::Real(_) => Err(err("Unexpected REAL column in Routine table")),
        ValueRef::Text(bytes) => {
            let s = std::str::from_utf8(bytes).map_err(|_| err("Non-UTF8 text column"))?;
            Ok(Value::String(s.to_owned()))
        }
        ValueRef::Blob(bytes) => {
            serde_json::from_slice(bytes).map_err(|_| err("Invalid JSON blob column"))
        }
    }
}

fn json_to_sql(value: &Value) -> Result<SqlValue, String> {
    match value {
        Value::Null => Ok(SqlValue::Null),
        Value::Bool(b) => Ok(SqlValue::Integer(if *b { 1 } else { 0 })),
        Value::Number(n) => {
            let i = n.as_i64().ok_or_else(|| err("Expected integer value"))?;
            Ok(SqlValue::Integer(i))
        }
        Value::String(s) => Ok(SqlValue::Text(s.clone())),
        Value::Array(_) | Value::Object(_) => Err(err("Expected scalar JSON value")),
    }
}

fn has_importance_column(conn: &Connection) -> Result<bool, String> {
    let mut stmt = conn
        .prepare("PRAGMA table_info(routines)")
        .map_err(|_| err("PRAGMA table_info failed"))?;
    let mut rows = stmt.query([]).map_err(|_| err("table_info query failed"))?;
    while let Some(row) = rows.next().map_err(|_| err("table_info step failed"))? {
        let name: String = row.get(1).map_err(|_| err("table_info col failed"))?;
        if name == "importance" {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Verify the Bot exists with matching owner, workspace, provider, and main thread.
/// Returns `(bot_id, policy_revision, main_thread_id)`.
pub fn identity(conn: &Connection, scope: &Scope) -> Result<(String, i64, String), String> {
    let mut stmt = conn
        .prepare(
            "SELECT b.settings, b.access, b.policy_revision, t.id \
             FROM bots b \
             JOIN threads t ON t.bot = b.id AND t.kind = 'main' \
             WHERE b.id = ?1 AND b.owner = ?2",
        )
        .map_err(|_| err("identity prepare failed"))?;
    let row = stmt
        .query_row([&scope.bot, &scope.owner], |r| {
            let settings_val = sql_json_column(r.get_ref(0)?);
            let access_val = sql_json_column(r.get_ref(1)?);
            let policy_rev: i64 = r.get(2)?;
            let main_thread: String = r.get(3)?;
            Ok((settings_val, access_val, policy_rev, main_thread))
        })
        .map_err(|_| err("Invalid or conflicting Routine transfer"))?;
    let settings = row.0?;
    let access = row.1?;
    check(
        settings.get("provider").and_then(|v| v.as_str()) == Some(scope.provider.as_str())
            && access.get("workspace").and_then(|v| v.as_str()) == Some(scope.workspace.as_str()),
    )?;
    Ok((scope.bot.clone(), row.2, row.3))
}

fn select_rows(
    conn: &Connection,
    table: &str,
    fields: &[&str],
    key: &str,
    value: &str,
) -> Result<Vec<Map<String, Value>>, String> {
    // Table, column and predicate names come exclusively from local constants.
    let sql = format!(
        "SELECT {} FROM {table} WHERE {key} = ?1 ORDER BY id",
        fields.join(",")
    );
    let mut stmt = conn
        .prepare(&sql)
        .map_err(|_| err("select_rows prepare failed"))?;
    let mut cursor = stmt
        .query([value])
        .map_err(|_| err("select_rows query failed"))?;
    let mut out = Vec::new();
    while let Some(row) = cursor.next().map_err(|_| err("select_rows step failed"))? {
        let mut map = Map::new();
        for (idx, field) in fields.iter().enumerate() {
            let val = sql_to_json(row.get_ref(idx).map_err(|_| err("col ref failed"))?)?;
            map.insert((*field).to_owned(), val);
        }
        out.push(map);
    }
    Ok(out)
}

pub fn portable(selection: &Value) -> Result<Map<String, Value>, String> {
    let obj = selection
        .as_object()
        .ok_or_else(|| err("Invalid or conflicting Routine transfer"))?;
    let mut result = Map::new();
    if let Some(model) = obj.get("model") {
        let s = model
            .as_str()
            .ok_or_else(|| err("Invalid or conflicting Routine transfer"))?;
        check(
            !s.is_empty()
                && s.len() <= 230
                && !s.starts_with('-')
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_./:+@-[]".contains(&b)),
        )?;
        result.insert("model".into(), Value::String(s.to_owned()));
    }
    if let Some(reasoning) = obj.get("reasoning") {
        let s = reasoning
            .as_str()
            .ok_or_else(|| err("Invalid or conflicting Routine transfer"))?;
        check(REASONING_VALUES.contains(&s))?;
        result.insert("reasoning".into(), Value::String(s.to_owned()));
    }
    if let Some(fast) = obj.get("fast") {
        let b = fast
            .as_bool()
            .ok_or_else(|| err("Invalid or conflicting Routine transfer"))?;
        result.insert("fast".into(), Value::Bool(b));
    }
    Ok(result)
}

pub fn snapshot(conn: &Connection, scope: &Scope) -> Result<Value, String> {
    let (bot, _, _) = identity(conn, scope)?;
    let has_priority = has_importance_column(conn)?;
    let mut def_fields: Vec<&str> = DEFINITION_BASE.to_vec();
    if has_priority {
        def_fields.push("importance");
    }
    let mut items = Vec::new();
    for mut item in select_rows(conn, "routines", &def_fields, "bot", &bot)? {
        if has_priority && item.get("importance").and_then(|v| v.as_str()) == Some("normal") {
            item.remove("importance");
        }
        let routine_id = item
            .get("id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| err("Missing routine id"))?
            .to_owned();
        let thread = item
            .get("thread")
            .and_then(|v| v.as_str())
            .ok_or_else(|| err("Missing routine thread"))?
            .to_owned();

        let (policy, settings) = conn
            .query_row(
                "SELECT r.access, s.settings FROM routines r \
                 JOIN conversation_settings s ON s.thread = r.thread AND s.bot = r.bot \
                 WHERE r.id = ?1",
                [&routine_id],
                |r| {
                    Ok((
                        sql_json_column(r.get_ref(0)?),
                        sql_json_column(r.get_ref(1)?),
                    ))
                },
            )
            .map_err(|_| err("Invalid or conflicting Routine transfer"))?;
        let policy = policy?;
        let settings = settings?;

        let selected_pages_empty = policy
            .get("selected_pages")
            .and_then(|v| v.as_array())
            .is_some_and(|a| a.is_empty());
        let connections_empty = match policy.get("connections") {
            None | Some(Value::Null) => true,
            Some(Value::Array(a)) => a.is_empty(),
            Some(Value::Object(m)) => m.is_empty(),
            _ => false,
        };
        check(
            policy.get("access").and_then(|v| v.as_str()) == Some("default")
                && selected_pages_empty
                && connections_empty
                && policy.get("workspace").and_then(|v| v.as_str())
                    == Some(scope.workspace.as_str()),
        )?;
        check(settings.get("provider").and_then(|v| v.as_str()) == Some(scope.provider.as_str()))?;

        let occurrences = select_rows(
            conn,
            "routine_occurrences",
            RUN_FIELDS,
            "routine",
            &routine_id,
        )?;
        check(occurrences.iter().all(|o| {
            !matches!(
                o.get("state").and_then(|v| v.as_str()),
                Some("queued" | "running")
            )
        }))?;

        let has_open_obligation: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM obligations WHERE thread = ?1 AND state IN ('owed','delivered'))",
                [&thread],
                |r| r.get(0),
            )
            .map_err(|_| err("obligations query failed"))?;
        check(!has_open_obligation)?;

        let turns = select_rows(conn, "turns", TURN_FIELDS, "thread", &thread)?;
        check(turns.iter().all(|t| {
            matches!(
                t.get("state").and_then(|v| v.as_str()),
                Some("answered" | "stopped" | "interrupted")
            )
        }))?;
        let messages = select_rows(conn, "messages", MESSAGE_FIELDS, "thread", &thread)?;

        let empty_selection = Value::Object(Map::new());
        let raw_selection = settings.get("selection").unwrap_or(&empty_selection);
        let sel = Value::Object(portable(raw_selection)?);

        items.push(json!({
            "definition": Value::Object(item),
            "selection": sel,
            "runs": occurrences.into_iter().map(Value::Object).collect::<Vec<_>>(),
            "messages": messages.into_iter().map(Value::Object).collect::<Vec<_>>(),
            "turns": turns.into_iter().map(Value::Object).collect::<Vec<_>>(),
        }));
    }
    Ok(json!({
        "version": 1,
        "scope": scope.to_json(),
        "items": items,
    }))
}

fn existing(
    conn: &Connection,
    table: &str,
    key: &str,
    column: &str,
    expected: &str,
) -> Result<bool, String> {
    let uid = valid_uid(key)?;
    let sql = format!("SELECT {column} FROM {table} WHERE id = ?1");
    let mut stmt = conn
        .prepare(&sql)
        .map_err(|_| err("existing prepare failed"))?;
    let mut rows = stmt
        .query([&uid])
        .map_err(|_| err("existing query failed"))?;
    match rows.next().map_err(|_| err("existing step failed"))? {
        None => Ok(false),
        Some(row) => {
            let val: String = row.get(0).map_err(|_| err("existing col failed"))?;
            check(val == expected)?;
            Ok(true)
        }
    }
}

fn exact_fields<'a>(value: &'a Value, names: &[&str]) -> Result<&'a Map<String, Value>, String> {
    let map = value
        .as_object()
        .ok_or_else(|| err("Invalid or conflicting Routine transfer"))?;
    check(map.len() == names.len() && names.iter().all(|k| map.contains_key(*k)))?;
    Ok(map)
}

fn insert_row(conn: &Connection, table: &str, cols: &[(&str, SqlValue)]) -> Result<(), String> {
    let names: Vec<&str> = cols.iter().map(|(k, _)| *k).collect();
    let placeholders: Vec<&str> = vec!["?"; cols.len()];
    let sql = format!(
        "INSERT INTO {table}({}) VALUES ({})",
        names.join(","),
        placeholders.join(",")
    );
    let values: Vec<&SqlValue> = cols.iter().map(|(_, v)| v).collect();
    conn.execute(&sql, params_from_iter(values))
        .map_err(|_| err("Invalid or conflicting Routine transfer"))?;
    Ok(())
}

pub fn restore(conn: &Connection, scope: &Scope, data: &Value) -> Result<(), String> {
    let (bot, policy_revision, main) = identity(conn, scope)?;
    let root = data
        .as_object()
        .ok_or_else(|| err("Invalid or conflicting Routine transfer"))?;
    check(root.get("version").and_then(|v| v.as_i64()) == Some(1))?;
    check(root.get("scope") == Some(&scope.to_json()))?;
    let items = root
        .get("items")
        .and_then(|v| v.as_array())
        .ok_or_else(|| err("Invalid or conflicting Routine transfer"))?;

    let has_priority = has_importance_column(conn)?;

    for item_val in items {
        let item = item_val
            .as_object()
            .ok_or_else(|| err("Invalid or conflicting Routine transfer"))?;
        let def_val = item
            .get("definition")
            .ok_or_else(|| err("Invalid or conflicting Routine transfer"))?;
        let has_imp_key = def_val
            .as_object()
            .is_some_and(|m| m.contains_key("importance"));
        let mut expected_def: Vec<&str> = DEFINITION_BASE.to_vec();
        if has_imp_key {
            expected_def.push("importance");
        }
        let d = exact_fields(def_val, &expected_def)?;
        let priority = match d.get("importance") {
            None => "normal",
            Some(v) => v
                .as_str()
                .ok_or_else(|| err("Invalid or conflicting Routine transfer"))?,
        };
        check(
            matches!(priority, "low" | "normal" | "high") && (has_priority || priority == "normal"),
        )?;

        let key = valid_uid(d["id"].as_str().ok_or_else(|| err("bad id"))?)?;
        let thread = valid_uid(d["thread"].as_str().ok_or_else(|| err("bad thread"))?)?;
        let created_by = valid_uid(
            d["created_by"]
                .as_str()
                .ok_or_else(|| err("bad created_by"))?,
        )?;
        let enabled = d["enabled"].as_i64().ok_or_else(|| err("bad enabled"))?;
        check((enabled == 0 || enabled == 1) && (enabled == 0 || d["deleted_at_ms"].is_null()))?;
        let name = d["name"].as_str().ok_or_else(|| err("bad name"))?;
        let objective = d["objective"]
            .as_str()
            .ok_or_else(|| err("bad objective"))?;
        let rule = d["recurrence"]
            .as_object()
            .ok_or_else(|| err("bad recurrence"))?;
        let rule_type = rule.get("type").and_then(|v| v.as_str());
        let floating_ok =
            rule_type == Some("floating") && rule.len() == 2 && rule.contains_key("cron");
        let zoned_ok = rule_type == Some("zoned")
            && rule.len() == 3
            && rule.contains_key("cron")
            && rule
                .get("zone")
                .and_then(|v| v.as_str())
                .is_some_and(|z| !z.is_empty() && z.chars().count() <= 128);
        check(floating_ok || zoned_ok)?;
        let cron_str = rule
            .get("cron")
            .and_then(|v| v.as_str())
            .ok_or_else(|| err("bad cron"))?;
        check(cron_str.split_whitespace().count() == 5)?;
        let recurrence_blob = canonical_json_bytes(&d["recurrence"])?;

        let sel_val = item
            .get("selection")
            .ok_or_else(|| err("missing selection"))?;
        let sel_map = portable(sel_val)?;
        check(sel_val.as_object() == Some(&sel_map))?;
        let settings_blob = canonical_json_bytes(&json!({
            "provider": scope.provider,
            "selection": Value::Object(sel_map.clone()),
        }))?;

        if existing(conn, "routines", &key, "bot", &bot)? {
            let (prior_thread, prior_rev, prior_created_by, prior_deleted): (
                String,
                i64,
                String,
                Option<i64>,
            ) = conn
                .query_row(
                    "SELECT thread, revision, created_by, deleted_at_ms FROM routines WHERE id = ?1",
                    [&key],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .map_err(|_| err("prior routine lookup failed"))?;
            let new_rev = d["revision"].as_i64().ok_or_else(|| err("bad revision"))?;
            let new_deleted = d["deleted_at_ms"].as_i64();
            check(
                prior_thread == thread
                    && prior_rev <= new_rev
                    && prior_created_by == created_by
                    && (prior_deleted.is_none() || prior_deleted == new_deleted),
            )?;

            let mut update_cols: Vec<(&str, SqlValue)> = Vec::new();
            for &col in &DEFINITION_BASE[3..] {
                let sql_v = if col == "recurrence" {
                    SqlValue::Blob(recurrence_blob.clone())
                } else {
                    json_to_sql(&d[col])?
                };
                update_cols.push((col, sql_v));
            }
            if has_priority {
                update_cols.push(("importance", SqlValue::Text(priority.to_owned())));
            }
            let set_clause: String = update_cols
                .iter()
                .map(|(k, _)| format!("{k} = ?"))
                .collect::<Vec<_>>()
                .join(",");
            let sql = format!("UPDATE routines SET {set_clause} WHERE id = ?");
            let mut params: Vec<SqlValue> = update_cols.into_iter().map(|(_, v)| v).collect();
            params.push(SqlValue::Text(key.clone()));
            conn.execute(&sql, params_from_iter(params.iter()))
                .map_err(|_| err("update routine failed"))?;

            let mut current_settings: Value = conn
                .query_row(
                    "SELECT settings FROM conversation_settings WHERE thread = ?1 AND bot = ?2",
                    [&thread, &bot],
                    |r| Ok(sql_json_column(r.get_ref(0)?)),
                )
                .map_err(|_| err("conversation_settings read failed"))??;
            let current_obj = current_settings
                .as_object_mut()
                .ok_or_else(|| err("bad conversation_settings"))?;
            let old_sel = current_obj
                .get("selection")
                .cloned()
                .unwrap_or_else(|| Value::Object(Map::new()));
            if portable(&old_sel)? != sel_map {
                let mut merged = Map::new();
                if let Some(old_map) = old_sel.as_object() {
                    for (k, v) in old_map {
                        if !matches!(k.as_str(), "model" | "reasoning" | "fast") {
                            merged.insert(k.clone(), v.clone());
                        }
                    }
                }
                for (k, v) in &sel_map {
                    merged.insert(k.clone(), v.clone());
                }
                current_obj.insert("selection".into(), Value::Object(merged));
                let encoded = canonical_json_bytes(&current_settings)?;
                conn.execute(
                    "UPDATE conversation_settings SET settings = ?1, revision = revision + 1 \
                     WHERE thread = ?2 AND bot = ?3",
                    rusqlite::params![encoded, thread, bot],
                )
                .map_err(|_| err("update conversation_settings failed"))?;
            }
            conn.execute(
                "UPDATE threads SET title = ?1 WHERE id = ?2 AND bot = ?3 AND kind = 'routine'",
                [name, &thread, &bot],
            )
            .map_err(|_| err("update thread title failed"))?;
        } else {
            let access_blob = canonical_json_bytes(&json!({
                "workspace": scope.workspace,
                "destination": scope.workspace,
                "access": "default",
                "selected_pages": [],
            }))?;
            insert_row(
                conn,
                "threads",
                &[
                    ("id", SqlValue::Text(thread.clone())),
                    ("bot", SqlValue::Text(bot.clone())),
                    ("kind", SqlValue::Text("routine".into())),
                    ("lifecycle", SqlValue::Text("active".into())),
                    ("title", SqlValue::Text(name.to_owned())),
                    ("created_at_ms", json_to_sql(&d["created_at_ms"])?),
                    ("updated_at_ms", json_to_sql(&d["updated_at_ms"])?),
                ],
            )?;
            for (participant, kind) in [
                (bot.clone(), "bot"),
                (format!("person:{}", scope.owner), "person"),
            ] {
                insert_row(
                    conn,
                    "participants",
                    &[
                        ("thread", SqlValue::Text(thread.clone())),
                        ("participant", SqlValue::Text(participant)),
                        ("kind", SqlValue::Text(kind.into())),
                    ],
                )?;
            }
            insert_row(
                conn,
                "conversation_settings",
                &[
                    ("thread", SqlValue::Text(thread.clone())),
                    ("bot", SqlValue::Text(bot.clone())),
                    ("settings", SqlValue::Blob(settings_blob)),
                ],
            )?;
            let mut routine_cols: Vec<(&str, SqlValue)> = Vec::new();
            for &col in DEFINITION_BASE {
                let v = if col == "recurrence" {
                    SqlValue::Blob(recurrence_blob.clone())
                } else {
                    json_to_sql(&d[col])?
                };
                routine_cols.push((col, v));
            }
            if has_priority {
                routine_cols.push(("importance", SqlValue::Text(priority.to_owned())));
            }
            routine_cols.push(("bot", SqlValue::Text(bot.clone())));
            routine_cols.push(("access", SqlValue::Blob(access_blob.clone())));
            routine_cols.push(("initial_access", SqlValue::Blob(access_blob)));
            routine_cols.push(("source_policy_revision", SqlValue::Integer(policy_revision)));
            insert_row(conn, "routines", &routine_cols)?;
        }

        let mut messages = HashSet::new();
        let person_sender = format!("person:{}", scope.owner);
        let msg_list = item
            .get("messages")
            .and_then(|v| v.as_array())
            .ok_or_else(|| err("missing messages"))?;
        for m_val in msg_list {
            let row = exact_fields(m_val, MESSAGE_FIELDS)?;
            let sender = row["sender"].as_str().ok_or_else(|| err("bad sender"))?;
            let kind = row["kind"].as_str().ok_or_else(|| err("bad kind"))?;
            let payload = row["payload"]
                .as_object()
                .ok_or_else(|| err("bad payload"))?;
            check(
                (sender == bot || sender == "routine" || sender == person_sender)
                    && matches!(kind, "words" | "setup_note" | "thread_reference"),
            )?;
            let attachments_empty = match payload.get("attachments") {
                None | Some(Value::Null) => true,
                Some(Value::Array(a)) => a.is_empty(),
                _ => false,
            };
            check(attachments_empty && payload.get("body").is_some_and(|v| v.is_string()))?;
            let msg_id = valid_uid(row["id"].as_str().ok_or_else(|| err("bad msg id"))?)?;
            messages.insert(msg_id.clone());
            if !existing(conn, "messages", &msg_id, "thread", &thread)? {
                let payload_blob = canonical_json_bytes(&row["payload"])?;
                insert_row(
                    conn,
                    "messages",
                    &[
                        ("id", SqlValue::Text(msg_id)),
                        ("sequence", json_to_sql(&row["sequence"])?),
                        ("sender", SqlValue::Text(sender.to_owned())),
                        ("kind", SqlValue::Text(kind.to_owned())),
                        ("payload", SqlValue::Blob(payload_blob)),
                        ("state", json_to_sql(&row["state"])?),
                        ("accepted_at_ms", json_to_sql(&row["accepted_at_ms"])?),
                        ("thread", SqlValue::Text(thread.clone())),
                    ],
                )?;
            }
        }

        let turn_list = item
            .get("turns")
            .and_then(|v| v.as_array())
            .ok_or_else(|| err("missing turns"))?;
        for t_val in turn_list {
            let turn = exact_fields(t_val, TURN_FIELDS)?;
            let state = turn["state"]
                .as_str()
                .ok_or_else(|| err("bad turn state"))?;
            check(
                matches!(state, "answered" | "stopped" | "interrupted")
                    && turn["details"].is_object(),
            )?;
            if !turn["reply_message"].is_null() {
                let reply_msg = valid_uid(
                    turn["reply_message"]
                        .as_str()
                        .ok_or_else(|| err("bad reply_message"))?,
                )?;
                check(state != "answered" || messages.contains(&reply_msg))?;
            }
            let turn_id = valid_uid(turn["id"].as_str().ok_or_else(|| err("bad turn id"))?)?;
            if !existing(conn, "turns", &turn_id, "thread", &thread)? {
                let details_blob = canonical_json_bytes(&turn["details"])?;
                insert_row(
                    conn,
                    "turns",
                    &[
                        ("id", SqlValue::Text(turn_id)),
                        ("reply_message", json_to_sql(&turn["reply_message"])?),
                        ("state", SqlValue::Text(state.to_owned())),
                        ("generation", json_to_sql(&turn["generation"])?),
                        ("stopped", json_to_sql(&turn["stopped"])?),
                        ("details", SqlValue::Blob(details_blob)),
                        ("created_at_ms", json_to_sql(&turn["created_at_ms"])?),
                        ("thread", SqlValue::Text(thread.clone())),
                        ("bot", SqlValue::Text(bot.clone())),
                        ("grant", SqlValue::Blob(b"{}".to_vec())),
                    ],
                )?;
            }
        }

        let run_list = item
            .get("runs")
            .and_then(|v| v.as_array())
            .ok_or_else(|| err("missing runs"))?;
        for o_val in run_list {
            let run = exact_fields(o_val, RUN_FIELDS)?;
            let state = run["state"].as_str().ok_or_else(|| err("bad run state"))?;
            check(matches!(
                state,
                "answered" | "missed" | "skipped" | "cancelled" | "failed"
            ))?;
            for k in ["message", "reply"] {
                if !run[k].is_null() {
                    let id = run[k].as_str().ok_or_else(|| err("bad run msg ref"))?;
                    check(messages.contains(id))?;
                }
            }
            let run_id = valid_uid(run["id"].as_str().ok_or_else(|| err("bad run id"))?)?;
            if existing(conn, "routine_occurrences", &run_id, "routine", &key)? {
                conn.execute(
                    "UPDATE routine_occurrences SET review = ?1, reviewed_at_ms = ?2 WHERE id = ?3",
                    rusqlite::params![
                        json_to_sql(&run["review"])?,
                        json_to_sql(&run["reviewed_at_ms"])?,
                        run_id
                    ],
                )
                .map_err(|_| err("update occurrence review failed"))?;
                continue;
            }
            if !run["card"].is_null() {
                let card_id = valid_uid(run["card"].as_str().ok_or_else(|| err("bad card"))?)?;
                check(!run["reply"].is_null())?;
                let reply_id = run["reply"].as_str().ok_or_else(|| err("bad reply"))?;
                let content = json!({
                    "body": "",
                    "attachments": [],
                    "references": [{
                        "thread": thread,
                        "ref_kind": "routine",
                        "occurrence": run_id,
                        "reply": reply_id,
                        "kind": "routine_result",
                    }],
                    "in_reply_to": Value::Null,
                    "deadline_ms": Value::Null,
                    "reply_to": "thread",
                });
                let seq: i64 = conn
                    .query_row(
                        "SELECT COALESCE(MAX(sequence), 0) + 1 FROM messages WHERE thread = ?1",
                        [&main],
                        |r| r.get(0),
                    )
                    .map_err(|_| err("next sequence query failed"))?;
                insert_row(
                    conn,
                    "messages",
                    &[
                        ("id", SqlValue::Text(card_id)),
                        ("thread", SqlValue::Text(main.clone())),
                        ("sequence", SqlValue::Integer(seq)),
                        ("sender", SqlValue::Text(bot.clone())),
                        ("kind", SqlValue::Text("thread_reference".into())),
                        ("payload", SqlValue::Blob(canonical_json_bytes(&content)?)),
                        ("state", SqlValue::Text("published".into())),
                        ("accepted_at_ms", json_to_sql(&run["updated_at_ms"])?),
                    ],
                )?;
            }
            let mut run_cols: Vec<(&str, SqlValue)> = Vec::new();
            for &col in RUN_FIELDS {
                run_cols.push((col, json_to_sql(&run[col])?));
            }
            run_cols.push(("routine", SqlValue::Text(key.clone())));
            insert_row(conn, "routine_occurrences", &run_cols)?;
        }
        let _ = objective;
    }

    // Refuse divergent history instead of silently replacing or dropping results.
    let current = snapshot(conn, scope)?;
    let mut received: HashMap<String, &Value> = HashMap::new();
    for item in items {
        let id = item
            .get("definition")
            .and_then(|d| d.get("id"))
            .and_then(|v| v.as_str())
            .ok_or_else(|| err("missing definition id"))?
            .to_owned();
        check(received.insert(id, item).is_none())?;
    }
    let current_items = current["items"]
        .as_array()
        .ok_or_else(|| err("missing current items"))?;
    for item in current_items {
        let id = item["definition"]["id"]
            .as_str()
            .ok_or_else(|| err("missing current id"))?;
        if let Some(expected) = received.remove(id) {
            check(item == expected)?;
        }
    }
    check(received.is_empty())?;
    Ok(())
}

/// Verified rejoin binding stored inside `<root>/bots/handoffs/<bot_uuid>.json`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedBinding {
    pub placement: String,
    pub revision: i64,
    pub selector: String,
    pub light: bool,
    pub tickets: Vec<String>,
}

/// Durable Routine handoff state machine for one placed Bot.
pub struct Handoff {
    pub db: PathBuf,
    pub scope: Scope,
    pub record: PathBuf,
    pub package: PathBuf,
    pub done: bool,
    pub activating: bool,
}

impl Handoff {
    pub fn record_path(root: &Path, bot_uuid: &str) -> Result<PathBuf, String> {
        let bot = valid_uid(bot_uuid)?;
        Ok(koru_agent_accounts::cloud_routes::handoffs_dir(root).join(format!("{bot}.json")))
    }

    pub fn new(root: &Path, scope: Scope) -> Result<Self, String> {
        let db = root.join("bots").join("engine.db");
        let record = Self::record_path(root, &scope.bot)?;
        let package = record.with_extension("pending");
        Ok(Self {
            db,
            scope,
            record,
            package,
            done: false,
            activating: false,
        })
    }

    pub fn save(&self, phase: &str, ticket: &Value, blob: &[u8]) -> Result<(), String> {
        atomic_write(&self.package, blob).map_err(|_| err("Failed to write handoff package"))?;
        let record = json!({
            "phase": phase,
            "scope": self.scope.to_json(),
            "transfer": Uuid::new_v4().to_string(),
            "ticket": json_fingerprint(ticket)?,
            "sha256": sha256_hex(blob),
        });
        atomic_write(&self.record, &canonical_json_bytes(&record)?)
            .map_err(|_| err("Failed to write handoff record"))?;
        Ok(())
    }

    /// Run initial snapshot + chunked upload (`begin1`/`part1`/`stage1`/`activate1`)
    /// or `resume1 <revision>` when reconnecting/rejoining.
    pub async fn start<F, Fut>(
        &mut self,
        mut rpc: F,
        ticket: &Value,
        revision: i64,
        resume: bool,
    ) -> Result<(), String>
    where
        F: FnMut(Vec<u8>) -> Fut,
        Fut: Future<Output = Result<Vec<u8>, String>>,
    {
        if resume {
            let reply = rpc(format!("resume1 {revision}").into_bytes()).await?;
            check(reply == b"ready")?;
            return Ok(());
        }
        let blob = with_immediate_tx(&self.db, |tx| {
            let data = snapshot(tx, &self.scope)?;
            let blob = pack(&data)?;
            self.save("outgoing", ticket, &blob)?;
            tx.execute(
                "UPDATE routines SET enabled = 0 WHERE bot = ?1 AND enabled = 1",
                [&self.scope.bot],
            )
            .map_err(|_| err("Failed to disable local routines"))?;
            Ok(blob)
        })?;

        check(rpc(format!("begin1 {revision}").into_bytes()).await? == b"send")?;
        for chunk in blob.chunks(CHUNK) {
            let encoded = base64::engine::general_purpose::STANDARD.encode(chunk);
            let mut cmd = Vec::with_capacity(6 + encoded.len());
            cmd.extend_from_slice(b"part1 ");
            cmd.extend_from_slice(encoded.as_bytes());
            check(rpc(cmd).await? == b"more")?;
        }
        let digest = sha256_hex(&blob);
        check(rpc(format!("stage1 {digest}").into_bytes()).await? == b"verified")?;
        self.activating = true;
        let cloud_record = json!({
            "phase": "cloud",
            "scope": self.scope.to_json(),
            "ticket": json_fingerprint(ticket)?,
            "sha256": digest,
        });
        atomic_write(&self.record, &canonical_json_bytes(&cloud_record)?)
            .map_err(|_| err("Failed to persist cloud handoff record"))?;
        check(rpc(b"activate1".to_vec()).await? == b"ready")?;
        Ok(())
    }

    /// Pull the exported routine package from the idle guest (`export1`/`read1`),
    /// dry-run restore against `engine.db` inside a rolled-back transaction, and
    /// persist `phase = "incoming"` before releasing the guest.
    pub async fn take<F, Fut>(&self, mut rpc: F, ticket: &Value) -> Result<(), String>
    where
        F: FnMut(Vec<u8>) -> Fut,
        Fut: Future<Output = Result<Vec<u8>, String>>,
    {
        let header = rpc(b"export1".to_vec()).await?;
        let header_str = std::str::from_utf8(&header).map_err(|_| err("Invalid export1 reply"))?;
        let mut parts = header_str.split_whitespace();
        let size: usize = parts
            .next()
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| err("Invalid export1 size"))?;
        let expected = parts.next().ok_or_else(|| err("Missing export1 digest"))?;
        check(parts.next().is_none() && size > 0 && size <= LIMIT + 65536)?;

        let mut blob = Vec::with_capacity(size);
        while blob.len() < size {
            let reply = rpc(format!("read1 {}", blob.len()).into_bytes()).await?;
            let chunk = base64::engine::general_purpose::STANDARD
                .decode(&reply)
                .map_err(|_| err("Invalid base64 in read1"))?;
            check(!chunk.is_empty() && chunk.len() <= CHUNK * 12)?;
            blob.extend_from_slice(&chunk);
        }
        check(blob.len() == size && sha256_hex(&blob) == expected)?;
        let data = unpack(&blob)?;

        // Dry-run verify inside a rolled-back IMMEDIATE transaction.
        {
            let mut conn = open_rw(&self.db)?;
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|_| err("BEGIN IMMEDIATE failed"))?;
            restore(&tx, &self.scope, &data)?;
            check(snapshot(&tx, &self.scope)? == data)?;
            tx.rollback().map_err(|_| err("ROLLBACK failed"))?;
        }
        self.save("incoming", ticket, &blob)?;
        Ok(())
    }

    pub fn mark_closed(&self, ticket: &Value) -> Result<(), String> {
        let raw = read_optional_bounded(&self.record, MAX_HANDOFF_RECORD_BYTES)
            .map_err(|_| err("Failed to read handoff record"))?
            .ok_or_else(|| err("Missing handoff record"))?;
        let mut receipt: Value =
            serde_json::from_slice(&raw).map_err(|_| err("Bad handoff JSON"))?;
        let obj = receipt
            .as_object_mut()
            .ok_or_else(|| err("Bad handoff JSON"))?;
        check(
            obj.get("scope") == Some(&self.scope.to_json())
                && obj.get("ticket").and_then(|v| v.as_str())
                    == Some(json_fingerprint(ticket)?.as_str()),
        )?;
        check(matches!(
            obj.get("phase").and_then(|v| v.as_str()),
            Some("incoming" | "outgoing" | "closed")
        ))?;
        obj.insert("phase".into(), Value::String("closed".into()));
        atomic_write(&self.record, &canonical_json_bytes(&receipt)?)
            .map_err(|_| err("Failed to write closed receipt"))?;
        Ok(())
    }

    pub fn finish(&mut self, ticket: &Value) -> Result<(), String> {
        let raw = read_optional_bounded(&self.record, MAX_HANDOFF_RECORD_BYTES)
            .map_err(|_| err("Failed to read handoff record"))?
            .ok_or_else(|| err("Missing handoff record"))?;
        let receipt: Value = serde_json::from_slice(&raw).map_err(|_| err("Bad handoff JSON"))?;
        let expected_ticket = json_fingerprint(ticket)?;
        check(
            receipt.get("scope") == Some(&self.scope.to_json())
                && receipt.get("ticket").and_then(|v| v.as_str()) == Some(expected_ticket.as_str())
                && receipt.get("phase").and_then(|v| v.as_str()) == Some("closed"),
        )?;
        let blob = std::fs::read(&self.package).map_err(|_| err("Missing handoff package"))?;
        check(receipt.get("sha256").and_then(|v| v.as_str()) == Some(sha256_hex(&blob).as_str()))?;

        let sender = format!("routine-handoff:{}", self.scope.bot);
        let key = valid_uid(
            receipt
                .get("transfer")
                .and_then(|v| v.as_str())
                .ok_or_else(|| err("Missing transfer id"))?,
        )?;
        let proof = sha256_bytes(&canonical_json_bytes(&receipt)?);
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| err("System clock before epoch"))?
            .as_millis() as i64;

        with_immediate_tx(&self.db, |tx| {
            let mut stmt = tx
                .prepare("SELECT digest FROM receipts WHERE sender = ?1 AND id = ?2")
                .map_err(|_| err("receipts lookup failed"))?;
            let mut rows = stmt
                .query([&sender, &key])
                .map_err(|_| err("receipts query failed"))?;
            if let Some(row) = rows.next().map_err(|_| err("receipts step failed"))? {
                let saved: Vec<u8> = row.get(0).map_err(|_| err("receipts digest failed"))?;
                check(saved.as_slice() == proof.as_slice())?;
            } else {
                drop(rows);
                drop(stmt);
                let data = unpack(&blob)?;
                restore(tx, &self.scope, &data)?;
                tx.execute(
                    "INSERT INTO receipts(sender, id, digest, answer, accepted_at_ms) \
                     VALUES(?1, ?2, ?3, ?4, ?5)",
                    rusqlite::params![sender, key, &proof[..], &b"true"[..], now_ms],
                )
                .map_err(|_| err("receipts insert failed"))?;
            }
            Ok(())
        })?;
        self.done = true;
        Ok(())
    }

    pub fn clean(&self) {
        let _ = std::fs::remove_file(&self.record);
        let _ = std::fs::remove_file(&self.package);
    }

    /// Persist `connection` binding metadata into the `phase = "cloud"` record
    /// BEFORE rotating `vm-<bot>.json`.
    pub fn save_binding(
        &self,
        placement: &str,
        revision: i64,
        selector: &str,
        light: bool,
        new_ticket: &ActiveTicket,
        previous_ticket: Option<&ActiveTicket>,
    ) -> Result<(), String> {
        let raw = read_optional_bounded(&self.record, MAX_HANDOFF_RECORD_BYTES)
            .map_err(|_| err("Missing cloud handoff."))?
            .ok_or_else(|| err("Missing cloud handoff."))?;
        let mut receipt: Value =
            serde_json::from_slice(&raw).map_err(|_| err("Missing cloud handoff."))?;
        let obj = receipt
            .as_object_mut()
            .ok_or_else(|| err("Missing cloud handoff."))?;
        check(
            obj.get("scope") == Some(&self.scope.to_json())
                && obj.get("phase").and_then(|v| v.as_str()) == Some("cloud"),
        )?;
        let mut tickets = vec![json_fingerprint(&new_ticket.to_value())?];
        if let Some(prev) = previous_ticket
            && prev.light == light
        {
            tickets.push(json_fingerprint(&prev.to_value())?);
        }
        obj.insert(
            "connection".into(),
            json!({
                "placement": placement,
                "revision": revision,
                "selector": selector,
                "host": "pool",
                "light": light,
                "tickets": tickets,
            }),
        );
        atomic_write(&self.record, &canonical_json_bytes(&receipt)?)
            .map_err(|_| err("Failed to save connection binding"))?;
        Ok(())
    }

    /// Validate a committed `phase = "cloud"` handoff binding against an
    /// existing `vm-<bot>.json` ticket for `rejoin-pool`.
    pub fn load_binding(
        &self,
        expected_selector: &str,
        expected_light: bool,
        ticket: &ActiveTicket,
    ) -> Result<SavedBinding, String> {
        let raw = read_optional_bounded(&self.record, MAX_HANDOFF_RECORD_BYTES)
            .map_err(|_| err("Placement changed. Reconnect refused."))?
            .ok_or_else(|| err("Placement changed. Reconnect refused."))?;
        let receipt: Value = serde_json::from_slice(&raw)
            .map_err(|_| err("Placement changed. Reconnect refused."))?;
        check(
            receipt.get("phase").and_then(|v| v.as_str()) == Some("cloud")
                && receipt.get("scope") == Some(&self.scope.to_json()),
        )?;
        let binding = receipt
            .get("connection")
            .and_then(|v| v.as_object())
            .ok_or_else(|| err("Placement changed. Reconnect refused."))?;
        let selector = binding
            .get("selector")
            .and_then(|v| v.as_str())
            .ok_or_else(|| err("Placement changed. Reconnect refused."))?;
        let light = binding
            .get("light")
            .and_then(|v| v.as_bool())
            .ok_or_else(|| err("Placement changed. Reconnect refused."))?;
        let placement = binding
            .get("placement")
            .and_then(|v| v.as_str())
            .ok_or_else(|| err("Placement changed. Reconnect refused."))?;
        let revision = binding
            .get("revision")
            .and_then(|v| v.as_i64())
            .ok_or_else(|| err("Placement changed. Reconnect refused."))?;
        // Accept native `"pool"`, omitted, or legacy 64-hex pin for seamless
        // rejoin across upgrades without requiring `agent37.*` markers.
        if let Some(host_val) = binding.get("host") {
            let host = host_val
                .as_str()
                .ok_or_else(|| err("Placement changed. Reconnect refused."))?;
            let valid_host = host == "pool" || (host.len() == 64 && is_lower_hex(host));
            check(valid_host)?;
        }
        let tickets_arr = binding
            .get("tickets")
            .and_then(|v| v.as_array())
            .ok_or_else(|| err("Placement changed. Reconnect refused."))?;
        let tickets: Vec<String> = tickets_arr
            .iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect();
        check(tickets.len() == tickets_arr.len())?;

        let fp = json_fingerprint(&ticket.to_value())?;
        check(
            selector == expected_selector
                && light == expected_light
                && placement.len() == 64
                && is_lower_hex(placement)
                && revision > 0
                && tickets.contains(&fp)
                && ticket.remote
                && ticket.light == expected_light,
        )?;
        Ok(SavedBinding {
            placement: placement.to_owned(),
            revision,
            selector: selector.to_owned(),
            light,
            tickets,
        })
    }
}
