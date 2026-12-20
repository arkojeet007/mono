// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::messages::{Output, OutputKind, Turn};
use rusqlite::{Connection, params};

// Legacy results predate disposition and only represent changed pages.
// Use this same decision both at confirmation and at reply publication.
fn output(record: &Record) -> Result<Option<Output>, Error> {
    let Some(Outcome::Applied { evidence, result }) = &record.outcome else {
        return Err(Error::StorageUnavailable);
    };
    outcomes::validate(record, record.outcome.as_ref().unwrap())?;
    if let Some(disposition) = result.get("disposition")
        && (disposition["changed"] != true
            || !matches!(disposition["document_kind"].as_str(), Some("page" | "note")))
    {
        return Ok(None);
    }
    Ok(Some(Output {
        id: record.output,
        operation: record.key.operation,
        kind: OutputKind::Page,
        reference: serde_json::to_value(evidence).map_err(|_| Error::StorageUnavailable)?,
    }))
}

/// The executing lease's turn owns the output, even when an earlier turn
/// recorded the intent. Provider prose and caller-chosen references are unused.
pub(crate) fn collect(connection: &Connection, turn: Turn) -> Result<Vec<Output>, Error> {
    // A crash admits a replacement turn. Only carry forward the exact
    // obligations accepted again by the same Bot in the same task scope.
    let keys:Vec<(Key,String)>=connection.prepare(
        "WITH attempts(id) AS (
            SELECT ?1 UNION
            SELECT old.id FROM turns current
            JOIN deliveries d ON d.turn=current.id AND d.state='accepted'
            JOIN delivery_obligations x ON x.delivery=d.id
            JOIN delivery_obligations prior ON prior.obligation=x.obligation
            JOIN deliveries original ON original.id=prior.delivery
            JOIN turns old ON old.id=original.turn AND old.bot=current.bot AND old.thread=current.thread
            WHERE current.id=?1 AND old.state='interrupted'
              AND json_extract(CAST(old.details AS TEXT),'$.workspace') IS json_extract(CAST(current.details AS TEXT),'$.workspace')
              AND json_extract(CAST(old.details AS TEXT),'$.reach') IS json_extract(CAST(current.details AS TEXT),'$.reach')
        )
        SELECT o.scope,o.bot,o.thread,o.id,a.id FROM operations o JOIN attempts a
          ON json_extract(CAST(o.lease AS TEXT),'$.binding.turn.id')=a.id
        WHERE o.state='applied' ORDER BY o.id")?
        .query_map([turn.id.to_string()], |row| Ok((row.get::<_,String>(0)?,row.get::<_,String>(1)?,row.get::<_,String>(2)?,row.get::<_,String>(3)?,row.get::<_,String>(4)?)))?
        .map(|row| { let (scope,bot,thread,operation,attempt)=row?; let id=|s:&str|Uuid::parse_str(s).map_err(|_|Error::StorageUnavailable);
            Ok((Key{scope,bot:id(&bot)?,thread:id(&thread)?,operation:id(&operation)?},attempt)) }).collect::<Result<_,Error>>()?;
    keys.iter()
        .map(|(key, attempt)| {
            let record = ledger::load(connection, key)?.ok_or(Error::StorageUnavailable)?;
            let owner = record
                .lease
                .as_ref()
                .ok_or(Error::StorageUnavailable)?
                .binding
                .turn;
            if owner.id.to_string() != *attempt || (owner.id == turn.id && owner != turn) {
                return Err(Error::StorageUnavailable);
            }
            output(&record)
        })
        .collect::<Result<Vec<_>, _>>()
        .map(|outputs| outputs.into_iter().flatten().collect())
}

pub(crate) fn attach(connection: &Connection, message: Uuid, output: &Output) -> Result<(), Error> {
    let changed = connection.execute(
        "UPDATE outputs SET message=?2 WHERE id=?1 AND operation=?3 AND reference=?4 AND EXISTS(SELECT 1 FROM messages m JOIN bots b ON b.id=m.sender WHERE m.id=?2 AND b.owner=outputs.scope AND b.id=outputs.bot AND m.thread=outputs.thread)",
        params![
            output.id.to_string(),
            message.to_string(),
            output.operation.to_string(),
            encode(&output.reference)?
        ],
    )?;
    if changed != 1 {
        return Err(Error::StorageUnavailable);
    }
    Ok(())
}

/// Record the applied fact as a typed history entry, even if the provider never
/// publishes. A replacement session can read it with the ordinary history
/// budget/cursor. It is evidence, not new work or a fabricated assistant reply.
/// Publish subsequently attaches the stable output to its exact reply.
pub(super) fn record_output(connection: &Connection, record: &Record) -> Result<(), Error> {
    let turn = record
        .lease
        .as_ref()
        .ok_or(Error::StorageUnavailable)?
        .binding
        .turn;
    let message:Option<String>=connection.query_row("SELECT COALESCE(json_extract(CAST(details AS TEXT),'$.published_message'),json_extract(CAST(details AS TEXT),'$.stopped_message')) FROM turns WHERE id=?1 AND generation=?2 AND worker_incarnation=?3 AND session=?4",
        params![turn.id.to_string(),turn.generation,turn.worker.to_string(),turn.session.to_string()],|r|r.get(0))?;
    let published = message
        .map(|id| Uuid::parse_str(&id).map_err(|_| Error::StorageUnavailable))
        .transpose()?;
    let output = output(record)?;
    let notice = Uuid::new_v4();
    let Some(Outcome::Applied { evidence, result }) = &record.outcome else {
        return Err(Error::StorageUnavailable);
    };
    let maker: String = connection.query_row(
        "SELECT name FROM bots WHERE id=?1 AND owner=?2",
        params![record.key.bot.to_string(), record.key.scope],
        |r| r.get(0),
    )?;
    let content = crate::messages::Content {
        body: String::new(),
        attachments: vec![],
        references: vec![match output.as_ref() {
            Some(output) => {
                serde_json::json!({"notice":"operation_applied","turn":turn.id,"maker_name":maker,"output":output.id,"operation":output.operation,"reference":output.reference})
            }
            None => {
                serde_json::json!({"notice":"operation_no_page","turn":turn.id,"maker_name":maker,"operation":record.key.operation,"changed":result["disposition"]["changed"]})
            }
        }],
        in_reply_to: None,
        deadline_ms: None,
        reply_to: crate::messages::ReplyTo::Thread,
    };
    connection.execute("INSERT INTO messages(id,thread,sequence,sender,kind,payload,state,accepted_at_ms) VALUES (?1,?2,?3,?4,'setup_note',?5,'published',?6)",
        params![notice.to_string(),record.key.thread.to_string(),crate::messages::next_sequence(connection,record.key.thread)?,record.key.bot.to_string(),encode(&content)?,evidence.confirmed_at_ms])?;
    let Some(output) = output else {
        return Ok(());
    };
    connection.execute("INSERT INTO outputs(id,message,operation,scope,bot,thread,kind,reference) VALUES (?1,?2,?3,?4,?5,?6,'page',?7)",
        params![output.id.to_string(),published.unwrap_or(notice).to_string(),record.key.operation.to_string(),record.key.scope,record.key.bot.to_string(),record.key.thread.to_string(),encode(&output.reference)?])?;
    // The turns table is append-only. Across Bots, generation and wall
    // time are not a conversation order. Compare the executing turns' row
    // positions, including when recovery has just proved an earlier write.
    if connection.query_row(
        "SELECT EXISTS(
        SELECT 1 FROM thread_artifacts a
        JOIN operations o ON o.thread=a.thread AND o.bot=a.bot AND o.id=a.operation_id
        JOIN turns later ON later.id=json_extract(CAST(o.lease AS TEXT),'$.binding.turn.id')
        JOIN turns current ON current.id=?1
        WHERE a.thread=?2 AND a.stable_key='doc:'||?3||':'||?4
          AND later.rowid>current.rowid)",
        params![
            turn.id.to_string(),
            record.key.thread.to_string(),
            evidence.workspace.to_string(),
            evidence.document.to_string()
        ],
        |row| row.get::<_, bool>(0),
    )? {
        return Ok(());
    }
    let changed = connection.execute(
        "INSERT INTO thread_artifacts(id,thread,owner,bot,bot_name_snapshot,kind,stable_key,
            workspace_id,document_id,operation_id,title_snapshot,created_at_ms,updated_at_ms)
         SELECT ?1,?2,b.owner,b.id,b.name,'document','doc:' || ?3 || ':' || ?4,
            ?3,?4,?5,?6,?7,?7 FROM bots b WHERE b.id=?8 AND b.owner=?9
         ON CONFLICT(thread,stable_key) DO UPDATE SET
            updated_at_ms=excluded.updated_at_ms, operation_id=excluded.operation_id,
            bot=excluded.bot, bot_name_snapshot=excluded.bot_name_snapshot,
            title_snapshot=excluded.title_snapshot",
        params![
            output.id.to_string(),
            record.key.thread.to_string(),
            evidence.workspace.to_string(),
            evidence.document.to_string(),
            record.key.operation.to_string(),
            evidence.title.trim(),
            evidence.confirmed_at_ms,
            record.key.bot.to_string(),
            record.key.scope,
        ],
    )?;
    if changed != 1 {
        return Err(Error::StorageUnavailable);
    }
    Ok(())
}
