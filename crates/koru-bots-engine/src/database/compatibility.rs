// SPDX-License-Identifier: MPL-2.0
//! Later writers can add work this reader cannot safely resume, even on
//! the same schema. Check before recovery, persistent pragmas or migration.
use super::{Connection, DATABASE_NAME, Error};
use koru_sqlite::OpenError;

fn storage(_: rusqlite::Error) -> OpenError {
    OpenError::Storage {
        database: DATABASE_NAME,
        operation: "check Bot compatibility in",
        detail: "cannot inspect pending work".into(),
    }
}

pub(crate) fn preflight(c: &Connection) -> Result<(), OpenError> {
    let version: i64 = c
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .map_err(storage)?;
    if version < 10 {
        return Ok(());
    }
    // An independently built schema 10 can have a different set of columns.
    // Version 9 is the last version with a single unambiguous layout.
    let unsupported = OpenError::SchemaTooNew {
        database: DATABASE_NAME,
        discovered: version,
        supported: 9,
    };
    let layout: bool = c
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('bots') WHERE name='scope')
         AND EXISTS(SELECT 1 FROM pragma_table_info('questions') WHERE name='answered_at_ms')
         AND EXISTS(SELECT 1 FROM pragma_table_info('routines') WHERE name='importance')",
            [],
            |r| r.get(0),
        )
        .map_err(storage)?;
    if !layout {
        return Err(unsupported);
    }
    let count = |sql| {
        c.query_row(sql, [], |r| r.get::<_, u64>(0))
            .map_err(storage)
    };
    let bots = count("SELECT count(*) FROM bots WHERE scope NOT IN ('workspace','profile')")?;
    let mut messages = 0_u64;
    let mut pending = c
        .prepare(
            "SELECT m.payload,COALESCE(rf.workspace_id,a.workspace_id) FROM messages m
        JOIN (SELECT DISTINCT message FROM inbox) i ON m.id=i.message
        LEFT JOIN room_floor rf ON rf.thread=m.thread
        LEFT JOIN thread_assignments a ON a.thread=m.thread AND a.draft=0
        WHERE json_type(CAST(m.payload AS TEXT),'$.workspace') IS NOT NULL
           OR json_type(CAST(m.payload AS TEXT),'$.global_recipients') IS NOT NULL",
        )
        .map_err(storage)?;
    for row in pending
        .query_map([], |r| {
            Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, Option<String>>(1)?))
        })
        .map_err(storage)?
    {
        let (bytes, fixed) = row.map_err(storage)?;
        messages += u64::from(!understands(&bytes, fixed.as_deref()));
    }
    let mut turns = 0_u64;
    let mut pending = c
        .prepare(
            "SELECT details FROM turns WHERE state NOT IN ('answered','stopped')
        AND (json_type(CAST(details AS TEXT),'$.workspace') IS NOT NULL
          OR json_type(CAST(details AS TEXT),'$.reach') IS NOT NULL)",
        )
        .map_err(storage)?;
    for row in pending
        .query_map([], |r| r.get::<_, Vec<u8>>(0))
        .map_err(storage)?
    {
        turns += u64::from(crate::reach::Task::details(&row.map_err(storage)?).is_err());
    }
    // Check the actual persisted intent with the same decoder as recovery.
    // An operation may belong to an ordinary Bot after a change of scope.
    let mut query = c
        .prepare("SELECT state,intent FROM operations WHERE state NOT IN ('applied','refused')")
        .map_err(storage)?;
    let mut operations = 0_u64;
    let mut rows = query.query([]).map_err(storage)?;
    while let Some(row) = rows.next().map_err(storage)? {
        if !matches!(
            row.get::<_, String>(0).map_err(storage)?.as_str(),
            "recorded" | "leased" | "unresolved"
        ) || !crate::operations::understands_intent(&row.get::<_, Vec<u8>>(1).map_err(storage)?)
        {
            operations += 1;
        }
    }
    if bots + messages + turns + operations > 0 {
        tracing::warn!(target: "koru_bots::scope", bots, messages, turns, operations, "unsupported Bot work");
        return Err(unsupported);
    }
    Ok(())
}

/// A stopped request can return to the inbox after a successful open.
/// Test the durable message even when a resumed delivery would reuse input.
pub(crate) fn check_message(c: &Connection, message: &str) -> Result<(), Error> {
    let (payload, fixed): (Vec<u8>, Option<String>) = c.query_row(
        "SELECT m.payload,COALESCE(rf.workspace_id,a.workspace_id) FROM messages m
        LEFT JOIN room_floor rf ON rf.thread=m.thread
        LEFT JOIN thread_assignments a ON a.thread=m.thread AND a.draft=0 WHERE m.id=?1",
        [message],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if !understands(&payload, fixed.as_deref()) {
        return Err(Error::SchemaTooNew);
    }
    Ok(())
}

fn understands(bytes: &[u8], fixed: Option<&str>) -> bool {
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        return false;
    };
    match v.get("workspace") {
        Some(w) => w
            .as_str()
            .filter(|s| fixed.is_none_or(|workspace| workspace == *s))
            .and_then(|s| uuid::Uuid::parse_str(s).ok())
            .is_some_and(|id| !id.is_nil()),
        None => v.get("global_recipients").is_none(),
    }
}
