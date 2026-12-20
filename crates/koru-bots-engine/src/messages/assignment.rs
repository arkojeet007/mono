// SPDX-License-Identifier: MPL-2.0
//! Reserving a thread only grants attachment staging. Assignment publishes the
//! conversation, work and Main pointer together, before any provider can run.
use super::*;
use koru_ai_core::bots::{
    assignment::{EntityOrigin, OriginCursor, SuppliedContextRef},
    references::LinkState,
};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::json;

#[derive(Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Assignment {
    pub id: Uuid,
    pub thread: Option<Uuid>,
    pub assignees: Vec<Uuid>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mentions: Vec<Uuid>,
    pub entity: EntityOrigin,
    pub instructions: String,
    pub supplied_context: Vec<SuppliedContextRef>,
    pub attachments: Vec<Uuid>,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub struct OriginLink {
    pub link_state: LinkState,
    pub link_seq: u64,
    pub link_doc_rev: u64,
}

/// Include absent and pending links so reopening after a crash can reconcile
/// the last removed pill. Only the stored origin owns this observation.
pub(crate) fn origins(
    c: &Connection,
    who: &Person,
    workspace: Uuid,
    document: Uuid,
    after: Option<OriginCursor>,
) -> Result<serde_json::Value, Error> {
    let mut items = c
        .prepare(
            "SELECT a.node_id,a.thread FROM thread_assignments a
         JOIN participants p ON p.thread=a.thread AND p.kind='person' AND p.participant=?1
         WHERE a.workspace_id=?2 AND a.document_id=?3 AND a.owner=?4 AND a.draft=0
           AND (?5 IS NULL OR a.node_id>?6 OR (a.node_id IS NOT NULL AND ?6 IS NULL)
                OR (a.node_id IS ?6 AND a.thread>?5))
         ORDER BY a.node_id,a.thread LIMIT 65",
        )?
        .query_map(
            params![
                who.sender,
                workspace.to_string(),
                document.to_string(),
                who.owner,
                after.map(|cursor| cursor.thread.to_string()),
                after
                    .and_then(|cursor| cursor.node_id)
                    .map(|id| id.to_string())
            ],
            |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, String>(1)?)),
        )?
        .map(|row| {
            let (node, thread) = row?;
            Ok(OriginCursor {
                node_id: node.map(id).transpose()?,
                thread: id(thread)?,
            })
        })
        .collect::<Result<Vec<_>, Error>>()?;
    let next = if items.len() > 64 {
        items.pop();
        items.last().copied()
    } else {
        None
    };
    Ok(json!({"items":items,"next":next}))
}

fn lead(
    c: &Connection,
    who: &Person,
    request: Uuid,
    assignees: &[Uuid],
    entity: &EntityOrigin,
    profile: Option<&crate::membership::ProfileWorkspaces>,
) -> Result<Uuid, Error> {
    room::distinct(assignees)?;
    if request.is_nil()
        || entity.workspace_id.is_nil()
        || entity.document_id.is_nil()
        || match entity.entity_kind.as_str() {
            "paragraph" | "task" => entity.node_id.is_none_or(|v| v.is_nil()),
            "document" => entity.node_id.is_some(),
            _ => true,
        }
        || entity.excerpt_snapshot.len() > 4096
    {
        return Err(Error::InvalidRequest);
    }
    for bot in assignees {
        room::authorize_member(c, who, *bot, entity.workspace_id, profile)?;
    }
    Ok(assignees[0])
}

fn reserve(
    c: &Connection,
    who: &Person,
    assignees: &[Uuid],
    entity: &EntityOrigin,
    now: i64,
) -> Result<Uuid, Error> {
    let thread = Uuid::new_v4();
    let bot = assignees[0];
    let key = thread.to_string();
    // Match RenameThread's conversation-title limit without changing the
    // original document title captured in the assignment.
    let title = entity.title_snapshot.chars().take(256).collect::<String>();
    c.execute(
        "INSERT INTO threads(id,bot,kind,title,lifecycle,created_at_ms,updated_at_ms)
         VALUES (?1,?2,'conversation',?3,'active',?4,?4)",
        params![key, bot.to_string(), title, now],
    )?;
    c.execute(
        "INSERT INTO participants(thread,participant,kind) VALUES (?1,?2,'person')",
        params![key, who.sender],
    )?;
    for &member in assignees {
        collaboration::participant(c, thread, member)?;
    }
    c.execute(
        "INSERT INTO thread_assignments(thread,owner,entity_kind,workspace_id,document_id,node_id,
           title_snapshot,excerpt_snapshot,supplied_context_json,draft,created_at_ms,updated_at_ms)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,x'5b5d',1,?9,?9)",
        params![
            key,
            who.owner,
            entity.entity_kind,
            entity.workspace_id.to_string(),
            entity.document_id.to_string(),
            entity.node_id.map(|n| n.to_string()),
            entity.title_snapshot,
            entity.excerpt_snapshot,
            now
        ],
    )?;
    Ok(thread)
}

#[cfg(test)]
pub(crate) fn prepare(
    db: &mut Database,
    who: &Person,
    request: Uuid,
    assignees: &[Uuid],
    entity: &EntityOrigin,
    now: i64,
) -> Result<Uuid, Error> {
    prepare_scoped(db, who, request, assignees, entity, now, None)
}
pub(crate) fn prepare_scoped(
    db: &mut Database,
    who: &Person,
    request: Uuid,
    assignees: &[Uuid],
    entity: &EntityOrigin,
    now: i64,
    profile: Option<&crate::membership::ProfileWorkspaces>,
) -> Result<Uuid, Error> {
    let tx = db.connection.transaction()?;
    let bot = lead(&tx, who, request, assignees, entity, profile)?;
    // Preparation and submission may use the same client-generated id.
    let subject = format!("prepare-assignment:{}", who.owner);
    let digest = receipts::digest("prepare-assignment", &(assignees, entity))?;
    if let Some(thread) = receipts::find::<Uuid>(&tx, &subject, request, &digest)? {
        let active: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM thread_assignments WHERE thread=?1 AND draft=1)",
            [thread.to_string()],
            |r| r.get(0),
        )?;
        if !active {
            return Err(Error::Expired);
        }
        authorize_including_drafts(&tx, who, thread)?;
        return Ok(thread);
    }
    let thread = reserve(&tx, who, assignees, entity, now)?;
    receipts::save(&tx, &subject, request, &digest, &thread, now)?;
    tx.commit()?;
    tracing::info!(target:"koru_bots::assign", %thread, %bot, "assignment prepared");
    Ok(thread)
}

pub(crate) fn receipt(
    c: &Connection,
    who: &Person,
    request: &Assignment,
    profile: Option<&crate::membership::ProfileWorkspaces>,
) -> Result<Option<Receipt<Accepted>>, Error> {
    lead(
        c,
        who,
        request.id,
        &request.assignees,
        &request.entity,
        profile,
    )?;
    let digest = receipts::digest("assign", request)?;
    let Some(answer) = receipts::find::<Accepted>(c, &who.receipt_subject(), request.id, &digest)?
    else {
        return Ok(None);
    };
    authorize_thread(c, who, answer.thread)?;
    crate::database::compatibility::check_message(c, &answer.message.to_string())?;
    Ok(Some(Receipt {
        answer,
        replayed: true,
    }))
}

#[cfg(test)]
pub(crate) fn assign(
    db: &mut Database,
    who: &Person,
    request: &Assignment,
    now: i64,
) -> Result<Receipt<Accepted>, Error> {
    assign_scoped(db, who, request, now, None)
}
pub(crate) fn assign_scoped(
    db: &mut Database,
    who: &Person,
    request: &Assignment,
    now: i64,
    profile: Option<&crate::membership::ProfileWorkspaces>,
) -> Result<Receipt<Accepted>, Error> {
    let tx = db.connection.transaction()?;
    if let Some(result) = receipt(&tx, who, request, profile)? {
        return Ok(result);
    }
    let bot = request.assignees[0];
    let entity = &request.entity;
    if request
        .supplied_context
        .iter()
        .any(|page| page.workspace_id != entity.workspace_id || page.document_id.is_nil())
    {
        return Err(Error::NotAllowed);
    }
    let thread = match request.thread {
        Some(thread) => {
            authorize_including_drafts(&tx, who, thread)?;
            thread
        }
        None if request.attachments.is_empty() => {
            reserve(&tx, who, &request.assignees, entity, now)?
        }
        None => return Err(Error::InvalidRequest),
    };
    // A staged file must never be redirected to a different bot or origin.
    let changed = tx.execute(
        "UPDATE thread_assignments SET draft=0,supplied_context_json=?1,updated_at_ms=?2
         WHERE thread=?3 AND draft=1 AND owner=?4 AND entity_kind=?5 AND workspace_id=?6
           AND document_id=?7 AND node_id IS ?8 AND title_snapshot=?9 AND excerpt_snapshot=?10
           AND EXISTS(SELECT 1 FROM threads WHERE id=?3 AND bot=?11 AND lifecycle='active')",
        params![
            encode(&request.supplied_context)?,
            now,
            thread.to_string(),
            who.owner,
            entity.entity_kind,
            entity.workspace_id.to_string(),
            entity.document_id.to_string(),
            entity.node_id.map(|n| n.to_string()),
            entity.title_snapshot,
            entity.excerpt_snapshot,
            bot.to_string()
        ],
    )?;
    if changed != 1 {
        return Err(Error::NotAllowed);
    }
    // Bind staged files to exactly the reserved members. Order beyond the
    // lead is routing metadata and grants no additional access.
    room::verify_members(&tx, thread, &request.assignees)?;
    if request.assignees.len() > 1 {
        room::create(&tx, who, thread, entity.workspace_id, bot, now)?;
    }
    let envelope = Envelope {
        id: request.id,
        to: bot,
        mentions: request.mentions.clone(),
        thread: Some(thread),
        body: request.instructions.clone(),
        attachments: request.attachments.iter().map(|id| json!(id)).collect(),
        references: vec![
            json!({"kind":"assignment","entity":entity,"supplied_context":request.supplied_context}),
        ],
        in_reply_to: None,
        deadline_ms: None,
        reply_to: ReplyTo::Thread,
    };
    let answer = accept::enqueue(&tx, who, &envelope, now, Some(entity.workspace_id), profile)?;
    let main: String = tx.query_row(
        "SELECT id FROM threads WHERE bot=?1 AND kind='main'",
        [bot.to_string()],
        |r| r.get(0),
    )?;
    collaboration::pointer(
        &tx,
        id(main)?,
        thread,
        bot,
        collaboration::Pointer::Assignment,
        now,
    )?;
    let digest = receipts::digest("assign", request)?;
    receipts::save(
        &tx,
        &who.receipt_subject(),
        request.id,
        &digest,
        &answer,
        now,
    )?;
    tx.commit()?;
    tracing::info!(target:"koru_bots::assign", %thread, %bot, attachments = request.attachments.len(), context_pages = request.supplied_context.len(), "assignment accepted");
    Ok(Receipt {
        answer,
        replayed: false,
    })
}

pub(crate) fn cancel(db: &mut Database, who: &Person, thread: Uuid) -> Result<Vec<Uuid>, Error> {
    let tx = db.connection.transaction()?;
    if retired_draft(&tx, who, thread)? {
        return Ok(Vec::new());
    }
    authorize_including_drafts(&tx, who, thread)?;
    let files = tx
        .prepare("SELECT id FROM attachments WHERE thread=?1 AND message IS NULL")?
        .query_map([thread.to_string()], |r| r.get::<_, String>(0))?
        .map(|row| id(row?))
        .collect::<Result<Vec<_>, _>>()?;
    remove_draft(&tx, &who.owner, &thread.to_string())?;
    tx.commit()?;
    Ok(files)
}

fn retirement(owner: &str, thread: Uuid) -> Result<(String, [u8; 32]), Error> {
    Ok((
        format!("retired-assignment-draft:{owner}"),
        receipts::digest("retired-assignment-draft", &(owner, thread))?,
    ))
}

/// Cleanup authority only. Never use an old receipt if a conversation exists
/// at that id now. In particular, Probe must keep returning false after cancel.
pub(crate) fn retired_draft(c: &Connection, who: &Person, thread: Uuid) -> Result<bool, Error> {
    let (subject, digest) = retirement(&who.owner, thread)?;
    Ok(c.query_row(
        "SELECT EXISTS(SELECT 1 FROM receipts WHERE sender=?1 AND id=?2 AND digest=?3)
            AND NOT EXISTS(SELECT 1 FROM threads WHERE id=?2)",
        params![subject, thread.to_string(), digest.as_slice()],
        |r| r.get(0),
    )?)
}

/// Only the caller's empty reservation may be reclaimed. The transaction also
/// removes file metadata, so late Stage or Assign cannot resurrect this draft.
pub(crate) fn remove_draft(c: &Connection, owner: &str, thread: &str) -> Result<(), Error> {
    // A crash may separate SQL retirement from gateway file deletion. Keep a
    // content-free tombstone for the reservation, like a pruned receipt. The
    // original reservation timestamp is all that survives besides its key.
    let (subject, digest) = retirement(owner, id(thread.to_owned())?)?;
    if c.execute(
        "INSERT INTO receipts(sender,id,digest,accepted_at_ms)
         SELECT ?3,thread,?4,created_at_ms FROM thread_assignments
         WHERE thread=?1 AND owner=?2 AND draft=1
         AND NOT EXISTS(SELECT 1 FROM messages WHERE thread=?1)",
        params![thread, owner, subject, digest.as_slice()],
    )? != 1
    {
        return Err(Error::NotAllowed);
    }
    c.execute("DELETE FROM thread_assignments WHERE thread=?1", [thread])?;
    c.execute("DELETE FROM attachments WHERE thread=?1", [thread])?;
    c.execute(
        "DELETE FROM conversation_settings WHERE thread=?1",
        [thread],
    )?;
    c.execute("DELETE FROM participants WHERE thread=?1", [thread])?;
    c.execute("DELETE FROM threads WHERE id=?1", [thread])?;
    Ok(())
}

/// A document position orders observations even if they leave link state
/// unchanged. The separate link sequence only counts visible transitions.
pub(crate) fn reconcile(
    db: &mut Database,
    who: &Person,
    thread: Uuid,
    present: bool,
    rev: u64,
    now: i64,
) -> Result<OriginLink, Error> {
    if rev == 0 || rev > i64::MAX as u64 {
        return Err(Error::InvalidRequest);
    }
    let tx = db.connection.transaction()?;
    authorize_thread(&tx, who, thread)?;
    let (state, seq, previous, observed): (String, u64, u64, Option<bool>) = tx
        .query_row(
            "SELECT link_state,link_seq,link_doc_rev,link_observed_present FROM thread_assignments
         WHERE thread=?1 AND owner=?2 AND draft=0",
            params![thread.to_string(), who.owner],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?
        .ok_or(Error::NotAllowed)?;
    let mut link = OriginLink {
        link_state: match state.as_str() {
            "pending" => LinkState::Pending,
            "linked" => LinkState::Linked,
            "unlinked" => LinkState::Unlinked,
            _ => return Err(Error::StorageUnavailable),
        },
        link_seq: seq,
        link_doc_rev: previous,
    };
    if rev == previous && observed != Some(present) {
        tracing::warn!(target:"koru_bots::assign", %thread, rev, "conflicting origin observation");
        return Err(Error::Conflict);
    }
    if rev > previous {
        let next = if present {
            LinkState::Linked
        } else if link.link_state == LinkState::Pending {
            LinkState::Pending
        } else {
            LinkState::Unlinked
        };
        link.link_seq += u64::from(link.link_state != next);
        link.link_state = next;
        link.link_doc_rev = rev;
        tx.execute(
            "UPDATE thread_assignments SET link_state=?1,link_seq=?2,link_doc_rev=?3,
             link_observed_present=?4,updated_at_ms=?5 WHERE thread=?6",
            params![
                match next {
                    LinkState::Pending => "pending",
                    LinkState::Linked => "linked",
                    LinkState::Unlinked => "unlinked",
                },
                link.link_seq,
                rev,
                present,
                now,
                thread.to_string()
            ],
        )?;
    }
    tx.commit()?;
    if link.link_seq != seq {
        tracing::info!(target:"koru_bots::assign", %thread, rev, link_seq = link.link_seq, "origin link changed");
    }
    Ok(link)
}

/// Retry a terminal assignment in the same transaction as the person's
/// command receipt. Reuse the original obligations and their bound files.
/// A stopped reply and any saved output remain immutable history.
pub(crate) fn retry(
    c: &Connection,
    who: &Person,
    thread: Uuid,
    bot: Uuid,
    turn: Uuid,
    now: i64,
) -> Result<(), Error> {
    let params = params![
        thread.to_string(),
        bot.to_string(),
        turn.to_string(),
        who.owner
    ];
    if let Some(details) = c
        .query_row(
            "SELECT t.details FROM turns t JOIN thread_assignments a ON a.thread=t.thread
         WHERE t.thread=?1 AND t.bot=?2 AND t.id=?3 AND a.owner=?4",
            params,
            |r| r.get::<_, Vec<u8>>(0),
        )
        .optional()?
    {
        crate::reach::Task::details(&details)?;
    }
    let changed = c.execute(
        "UPDATE turns AS t SET details=CAST(json_set(CAST(details AS TEXT),
             '$.assignment_retried',json('true'),'$.fresh_session',json('true')) AS BLOB)
         WHERE thread=?1 AND bot=?2 AND id=?3 AND state IN ('stopped','interrupted')
           AND json_extract(CAST(details AS TEXT),'$.assignment_retried') IS NULL
           AND EXISTS(SELECT 1 FROM thread_assignments WHERE thread=?1 AND owner=?4 AND draft=0)
           AND NOT EXISTS(SELECT 1 FROM turns WHERE thread=?1 AND bot=?2 AND generation>t.generation)
           AND NOT EXISTS(SELECT 1 FROM inbox WHERE thread=?1)",
        params,
    )?;
    if changed != 1 {
        return Err(Error::StaleTurn);
    }
    // A failed start may not have had a delivery yet. In that case Stop
    // captured the first waiting request, not an arbitrary old cancellation.
    let queued = c.execute(
        "INSERT INTO inbox(id,thread,message,bot,accepted_at_ms)
         SELECT o.id,o.thread,o.message,o.bot,?4 FROM obligations o
         JOIN messages m ON m.id=o.message
         WHERE o.thread=?1 AND o.bot=?2 AND o.state IN ('cancelled','refused')
           AND o.answered_by IS NULL AND m.sender=?5
           AND (o.id IN (SELECT x.obligation FROM delivery_obligations x
                         JOIN deliveries d ON d.id=x.delivery WHERE d.turn=?3)
                OR o.id=(SELECT json_extract(CAST(details AS TEXT),'$.stopped_pending')
                         FROM turns WHERE id=?3))",
        params![
            thread.to_string(),
            bot.to_string(),
            turn.to_string(),
            now,
            who.sender
        ],
    )?;
    if queued == 0 {
        return Err(Error::StaleTurn);
    }
    // Reject a retry before the transaction can make old work runnable.
    let mut messages = c.prepare("SELECT message FROM inbox WHERE thread=?1 AND bot=?2")?;
    for message in messages.query_map(params![thread.to_string(), bot.to_string()], |r| {
        r.get::<_, String>(0)
    })? {
        crate::database::compatibility::check_message(c, &message?)?;
    }
    c.execute(
        "UPDATE obligations SET state='owed' WHERE id IN
        (SELECT id FROM inbox WHERE thread=?1 AND bot=?2)",
        params![thread.to_string(), bot.to_string()],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests;
