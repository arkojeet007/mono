// SPDX-License-Identifier: MPL-2.0
//! A reference is a pointer, not a second transcript. Resolve each pointer
//! against its authorized thread and, for a Routine, its exact firing.

use crate::{
    Database, Error,
    messages::{self, Person},
};
pub use koru_ai_core::bots::references::*;
use rusqlite::{Connection, OptionalExtension, params};
use uuid::Uuid;

#[cfg(test)]
mod tests;

impl Database {
    pub(crate) fn thread_artifacts(
        &self,
        who: &Person,
        thread: Uuid,
        before: Option<ArtifactCursor>,
        limit: u32,
    ) -> Result<serde_json::Value, Error> {
        if !(1..=32).contains(&limit) {
            return Err(Error::InvalidRequest);
        }
        messages::authorize_thread(&self.connection, who, thread)?;
        let mut statement = self.connection.prepare_cached(
            "SELECT id,kind,substr(title_snapshot,1,256),workspace_id,document_id,
                    attachment_id,mime_type,byte_count,updated_at_ms,bot,bot_name_snapshot
             FROM thread_artifacts WHERE thread=?1 AND owner=?2
               AND (?3 IS NULL OR ((kind='document'),updated_at_ms,id)<(?3,?4,?5))
             ORDER BY kind='document' DESC,updated_at_ms DESC,id DESC LIMIT ?6",
        )?;
        let mut rows = statement.query(params![
            thread.to_string(),
            who.owner,
            before.map(|c| c.document),
            before.map(|c| c.updated_at_ms),
            before.map(|c| c.id.to_string()),
            limit + 1
        ])?;
        let mut items = Vec::with_capacity(limit as usize);
        let mut next = None;
        while let Some(row) = rows.next()? {
            if items.len() == limit as usize {
                next = items.last().map(|item: &ThreadArtifact| ArtifactCursor {
                    document: item.kind == ArtifactKind::Document,
                    updated_at_ms: item.updated_at_ms,
                    id: item.id,
                });
                break;
            }
            items.push(ThreadArtifact {
                bot: row.get::<_, Option<String>>(9)?.map(uuid).transpose()?,
                bot_name_snapshot: row.get(10)?,
                id: uuid(row.get(0)?)?,
                kind: artifact_kind(&row.get::<_, String>(1)?)?,
                title: row.get(2)?,
                workspace_id: row.get::<_, Option<String>>(3)?.map(uuid).transpose()?,
                document_id: row.get::<_, Option<String>>(4)?.map(uuid).transpose()?,
                attachment_id: row.get::<_, Option<String>>(5)?.map(uuid).transpose()?,
                mime_type: row.get(6)?,
                byte_count: row.get(7)?,
                updated_at_ms: row.get(8)?,
            });
        }
        tracing::debug!(target:"koru_bots::assign", %thread, limit, count=items.len(), "resolved artifacts");
        Ok(serde_json::json!({"items":items,"next":next}))
    }

    pub fn reference_summaries(
        &self,
        who: &Person,
        targets: &[ReferenceTarget],
    ) -> Result<Vec<ReferenceSummary>, Error> {
        if targets.len() > MAX_REFERENCE_TARGETS {
            return Err(Error::InvalidRequest);
        }
        tracing::debug!(target:"koru_bots::assign", targets = targets.len(), "resolving references");
        let mut items = Vec::with_capacity(targets.len());
        for &target in targets {
            let id = target.thread().as_uuid();
            messages::authorize_including_drafts(&self.connection, who, id)?;
            if let Some(item) = summary(&self.connection, target)? {
                if serde_json::to_vec(&item)
                    .map_err(|_| Error::StorageUnavailable)?
                    .len()
                    > MAX_REFERENCE_BYTES
                {
                    return Err(Error::InputTooSmall);
                }
                items.push(item);
            }
        }
        Ok(items)
    }
}

fn uuid(value: String) -> Result<Uuid, Error> {
    Uuid::parse_str(&value).map_err(|_| Error::StorageUnavailable)
}

// Match serde_json's compact formatter, excluding the enclosing quotes.
// Stop at the cap even for an older thread with an unusually long title.
fn bounded(mut text: String, mut remaining: usize) -> String {
    for (index, ch) in text.char_indices() {
        let cost = match ch {
            '"' | '\\' | '\n' | '\r' | '\t' | '\u{8}' | '\u{c}' => 2,
            '\0'..='\u{1f}' => 6,
            _ => ch.len_utf8(),
        };
        if cost > remaining {
            text.truncate(index);
            break;
        }
        remaining -= cost;
    }
    text
}

/// The same bounded origin travels with a reference and an attention item.
/// Only a submitted assignment supplies these columns, never message prose.
pub(crate) struct OriginColumns {
    entity_kind: String,
    workspace: String,
    document: Option<String>,
    node: Option<String>,
    title: String,
}

impl OriginColumns {
    pub(crate) fn read(row: &rusqlite::Row<'_>, first: usize) -> rusqlite::Result<Option<Self>> {
        let Some(entity_kind) = row.get(first)? else {
            return Ok(None);
        };
        Ok(Some(Self {
            entity_kind,
            workspace: row.get(first + 1)?,
            document: row.get(first + 2)?,
            node: row.get(first + 3)?,
            title: row.get(first + 4)?,
        }))
    }

    pub(crate) fn resolve(self) -> Result<ReferenceOrigin, Error> {
        Ok(ReferenceOrigin {
            entity_kind: bounded(self.entity_kind, 24),
            workspace_id: uuid(self.workspace)?,
            document_id: self.document.map(uuid).transpose()?,
            node_id: self.node.map(uuid).transpose()?,
            title_snapshot: bounded(self.title, 120),
        })
    }
}

/// Sequence is the only monotonic ordering inside a conversation. Accepted
/// handovers, stopped output, setup notes and a person's words are not replies.
pub(crate) fn newest_reply(
    c: &Connection,
    thread: &str,
) -> Result<Option<koru_ai_core::bots::threads::ReplyPosition>, Error> {
    let row = c
        .prepare_cached(
            "SELECT id,sequence FROM messages WHERE thread=?1 AND state='published'
         AND kind='words' AND sender NOT LIKE 'person:%' ORDER BY sequence DESC LIMIT 1",
        )?
        .query_row([thread], |r| Ok((r.get::<_, String>(0)?, r.get(1)?)))
        .optional()?;
    row.map(|(id, position)| {
        Ok(koru_ai_core::bots::threads::ReplyPosition {
            id: uuid(id)?,
            position,
        })
    })
    .transpose()
}

fn summary(c: &Connection, target: ReferenceTarget) -> Result<Option<ReferenceSummary>, Error> {
    let thread = target.thread().to_string();
    let Some((title,updated_at_ms,origin,link)) = c.prepare_cached(
        "SELECT substr(t.title,1,160),t.updated_at_ms,a.entity_kind,a.workspace_id,a.document_id,
                a.node_id,substr(a.title_snapshot,1,120),a.link_state
         FROM threads t LEFT JOIN thread_assignments a ON a.thread=t.id
         WHERE t.id=?1 AND COALESCE(a.draft,0)=0")?.query_row([&thread],|r| Ok((
            r.get(0)?,r.get(1)?,OriginColumns::read(r, 2)?,
            r.get::<_,Option<String>>(7)?))).optional()? else {
        return Ok(None);
    };
    let origin = origin.map(OriginColumns::resolve).transpose()?;
    let link_state = match link.as_deref() {
        Some("pending") => Some(LinkState::Pending),
        Some("unlinked") => Some(LinkState::Unlinked),
        Some("linked") => Some(LinkState::Linked),
        None => None,
        _ => return Err(Error::StorageUnavailable),
    };
    let mut participants = c
        .prepare_cached(
            "SELECT b.id,substr(b.name,1,48),b.avatar,b.lifecycle='active' FROM participants p
         JOIN bots b ON b.id=p.participant JOIN threads t ON t.id=p.thread
         WHERE p.thread=?1 AND p.kind='bot'
         ORDER BY b.id=t.bot DESC,b.id LIMIT 8",
        )?
        .query_map([&thread], |r| {
            Ok((r.get::<_, String>(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?
        .map(|r| {
            let (id, name, avatar, active) = r?;
            Ok(ReferenceParticipant {
                bot_id: uuid(id)?,
                name: bounded(name, 48),
                avatar,
                active,
                deleted: false,
            })
        })
        .collect::<Result<Vec<_>, Error>>()?;
    if participants.len() < 8 {
        let mut removed = c.prepare_cached(
            "SELECT json_extract(j.value,'$.bot_id'),substr(json_extract(j.value,'$.name'),1,48),json_extract(j.value,'$.avatar')
             FROM room_floor f,json_each(CAST(f.removed_participants_json AS TEXT)) j
             WHERE f.thread=?1 LIMIT ?2")?;
        let mut rows = removed.query(params![thread, 8 - participants.len()])?;
        while let Some(row) = rows.next()? {
            participants.push(ReferenceParticipant {
                bot_id: uuid(row.get(0)?)?,
                name: bounded(row.get(1)?, 48),
                avatar: row.get(2)?,
                active: false,
                deleted: true,
            });
        }
    }
    let mut item = ReferenceSummary {
        target,
        status: ReferenceStatus::Idle,
        duration_ms: None,
        reply: None,
        newest_reply: newest_reply(c, &thread)?,
        artifact_count: 0,
        primary_artifact: None,
        title: bounded(title, 160),
        participants,
        origin,
        link_state,
        updated_at_ms,
    };
    match target {
        ReferenceTarget::Conversation { .. } => {
            conversation(c, &thread, &mut item)?;
            artifacts(c, &thread, None, &mut item)?;
        }
        ReferenceTarget::RoutineOccurrence { occurrence, .. } => {
            let id = occurrence.to_string();
            let Some((state, started, finished, reply)) = c
                .prepare_cached(
                    "SELECT o.state,o.recorded_at_ms,o.updated_at_ms,o.reply
                 FROM routine_occurrences o JOIN routines r ON r.id=o.routine
                 WHERE r.thread=?1 AND o.id=?2",
                )?
                .query_row(params![thread, id], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, Option<String>>(3)?,
                    ))
                })
                .optional()?
            else {
                return Ok(None);
            };
            item.status = match state.as_str() {
                "queued" | "running" => ReferenceStatus::Working,
                "answered" => ReferenceStatus::Replied,
                "cancelled" => ReferenceStatus::Stopped,
                "failed" => ReferenceStatus::Failed,
                "skipped" => ReferenceStatus::Skipped,
                "missed" => ReferenceStatus::Missed,
                _ => return Err(Error::StorageUnavailable),
            };
            item.updated_at_ms = finished;
            if item.status != ReferenceStatus::Working {
                item.duration_ms = Some(finished.saturating_sub(started).max(0) as u64);
            }
            item.reply = reply.map(uuid).transpose()?;
            artifacts(c, &thread, Some(&id), &mut item)?;
        }
    }
    Ok(Some(item))
}

fn conversation(c: &Connection, thread: &str, item: &mut ReferenceSummary) -> Result<(), Error> {
    let latest = c.prepare_cached(
        "SELECT t.state,t.reply_message,t.created_at_ms,m.accepted_at_ms
         FROM turns t LEFT JOIN messages m ON m.id=t.reply_message
         WHERE t.thread=?1 AND NOT EXISTS (
             SELECT 1 FROM turns n WHERE n.thread=t.thread AND n.bot=t.bot AND n.generation>t.generation)
         ORDER BY t.state IN ('needs_you','parked') DESC,
             t.state IN ('running','queued') DESC,t.created_at_ms DESC,t.id DESC LIMIT 1")?
        .query_row([thread],|r|Ok((r.get::<_,String>(0)?,r.get::<_,Option<String>>(1)?,
            r.get::<_,i64>(2)?,r.get::<_,Option<i64>>(3)?))).optional()?;
    let (queued, paused): (bool, bool) = c
        .prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM inbox WHERE thread=?1),
        EXISTS(SELECT 1 FROM room_floor WHERE thread=?1 AND paused_reason='hop_limit')",
        )?
        .query_row([thread], |r| Ok((r.get(0)?, r.get(1)?)))?;
    item.status = match latest.as_ref().map(|t| t.0.as_str()) {
        _ if paused => ReferenceStatus::NeedsYou,
        Some("needs_you" | "parked") => ReferenceStatus::NeedsYou,
        _ if queued => ReferenceStatus::Working,
        Some("answered") => ReferenceStatus::Replied,
        Some("stopped") => ReferenceStatus::Stopped,
        Some("running" | "queued") => ReferenceStatus::Working,
        Some("interrupted") => ReferenceStatus::Failed,
        None => ReferenceStatus::Idle,
        _ => return Err(Error::StorageUnavailable),
    };
    if let Some((_, reply, start, Some(end))) = latest {
        if matches!(
            item.status,
            ReferenceStatus::Replied | ReferenceStatus::Stopped
        ) {
            item.reply = reply.map(uuid).transpose()?;
            item.duration_ms = Some(end.saturating_sub(start).max(0) as u64);
        }
    }
    Ok(())
}

const THREAD_ARTIFACTS: &str = "
SELECT id,kind,substr(title_snapshot,1,120),workspace_id,document_id,attachment_id,count(*) OVER ()
FROM thread_artifacts WHERE thread=?1
ORDER BY kind='document' DESC,updated_at_ms DESC,id DESC LIMIT 1";

// Include all deliveries, even superseded attempts. A stopped attempt may
// already have saved work before the retry answered. The reply also covers
// older outputs whose operation no longer carries its execution lease.
const OCCURRENCE_ARTIFACTS:&str="
WITH firing AS (
    SELECT message,reply FROM routine_occurrences WHERE id=?2
), executing AS (
    SELECT d.turn FROM firing f JOIN obligations o ON o.message=f.message
    JOIN delivery_obligations x ON x.obligation=o.id JOIN deliveries d ON d.id=x.delivery
), evidence AS (
    SELECT o.id,'document' kind,COALESCE(trim(json_extract(CAST(o.reference AS TEXT),'$.title')),'') title,
           json_extract(CAST(o.reference AS TEXT),'$.workspace') workspace,
           json_extract(CAST(o.reference AS TEXT),'$.document') document,NULL attachment,
           COALESCE(CAST(json_extract(CAST(o.reference AS TEXT),'$.confirmed_at_ms') AS INTEGER),m.accepted_at_ms) at_ms
    FROM outputs o JOIN messages m ON m.id=o.message
    LEFT JOIN operations op ON op.scope=o.scope AND op.bot=o.bot AND op.thread=o.thread AND op.id=o.operation
    WHERE o.thread=?1 AND (o.message=(SELECT reply FROM firing)
        OR json_extract(CAST(op.lease AS TEXT),'$.binding.turn.id') IN (SELECT turn FROM executing))
    UNION ALL
    SELECT json_extract(CAST(m.payload AS TEXT),'$.references[0].artifact'),
           json_extract(CAST(m.payload AS TEXT),'$.references[0].kind'),
           json_extract(CAST(m.payload AS TEXT),'$.references[0].file_name'),
           NULL,NULL,a.id,m.accepted_at_ms
    FROM messages m JOIN attachments a ON a.message=m.id AND a.thread=m.thread
    WHERE m.thread=?1 AND m.kind='setup_note'
      AND json_extract(CAST(m.payload AS TEXT),'$.references[0].notice')='artifact_published'
      AND json_extract(CAST(m.payload AS TEXT),'$.references[0].turn') IN (SELECT turn FROM executing)
), ranked AS (
    SELECT *,ROW_NUMBER() OVER (PARTITION BY workspace,document,attachment ORDER BY at_ms DESC,id DESC) AS n
    FROM evidence WHERE attachment IS NOT NULL OR (workspace IS NOT NULL AND document IS NOT NULL)
)
SELECT id,kind,substr(title,1,120),workspace,document,attachment,count(*) OVER ()
FROM ranked WHERE n=1 ORDER BY kind='document' DESC,at_ms DESC,id DESC LIMIT 1";

fn artifact_kind(value: &str) -> Result<ArtifactKind, Error> {
    match value {
        "document" => Ok(ArtifactKind::Document),
        "file" => Ok(ArtifactKind::File),
        "image" => Ok(ArtifactKind::Image),
        _ => Err(Error::StorageUnavailable),
    }
}

fn artifacts(
    c: &Connection,
    thread: &str,
    occurrence: Option<&str>,
    item: &mut ReferenceSummary,
) -> Result<(), Error> {
    let (sql, args): (&str, &[&dyn rusqlite::ToSql]) = match occurrence {
        Some(ref id) => (OCCURRENCE_ARTIFACTS, &[&thread, id]),
        None => (THREAD_ARTIFACTS, &[&thread]),
    };
    if let Some((id, kind, title, workspace, document, attachment, count)) = c
        .prepare_cached(sql)?
        .query_row(args, |r| {
            Ok((
                r.get(0)?,
                r.get::<_, String>(1)?,
                r.get(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, Option<String>>(5)?,
                r.get(6)?,
            ))
        })
        .optional()?
    {
        item.artifact_count = count;
        item.primary_artifact = Some(ReferenceArtifact {
            id: uuid(id)?,
            kind: artifact_kind(&kind)?,
            title: bounded(title, 120),
            workspace_id: workspace.map(uuid).transpose()?,
            document_id: document.map(uuid).transpose()?,
            attachment_id: attachment.map(uuid).transpose()?,
        });
    }
    Ok(())
}
