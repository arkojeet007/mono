// SPDX-License-Identifier: MPL-2.0
//! Bounded window lists over maintained thread metadata, never transcript scans.
use super::*;
use crate::membership::bot_workspace;
use rusqlite::{Connection, params};

fn limit(limit: u16) -> Result<usize, Error> {
    if limit == 0 || limit > 100 {
        Err(Error::InvalidRequest)
    } else {
        Ok(usize::from(limit))
    }
}
fn threads(
    c: &Connection,
    who: &Person,
    mut keys: Vec<String>,
    limit: usize,
) -> Result<(Vec<Thread>, bool), Error> {
    let mut more = keys.len() > limit;
    keys.truncate(limit);
    let mut items = vec![];
    // Reserve the page wrapper and cursor as well as array punctuation.
    let mut bytes = 256;
    for key in keys {
        let item = read::display_thread(c, who, id(key)?)?;
        let size = encode(&item)?.len() + 1;
        if bytes + size > MAX_COMMAND_BYTES {
            if items.is_empty() {
                return Err(Error::InputTooSmall);
            }
            more = true;
            break;
        }
        bytes += size;
        items.push(item);
    }
    Ok((items, more))
}
pub(super) fn conversations(
    c: &Connection,
    who: &Person,
    bot: Uuid,
    after: Option<ConversationCursor>,
    count: u16,
) -> Result<Value, Error> {
    let count = limit(count)?;
    messages::authorize_bot(c, who, bot)?;
    // Creating or editing a Routine reserves its session, but does not yet
    // create a conversation to read. Use the indexed message existence check
    // before pagination; timestamps also change on rename and are not evidence.
    let keys = c.prepare("SELECT t.id FROM threads t JOIN participants pb ON pb.thread=t.id AND pb.kind='bot' AND pb.participant=?1 WHERE t.lifecycle='active' AND NOT EXISTS(SELECT 1 FROM thread_assignments a WHERE a.thread=t.id AND a.draft=1) AND (t.kind='between_bots' OR EXISTS(SELECT 1 FROM participants p WHERE p.thread=t.id AND p.kind='person' AND p.participant=?2)) AND (t.kind<>'routine' OR EXISTS(SELECT 1 FROM messages m WHERE m.thread=t.id)) AND (?3 IS NULL OR (t.kind='main')<?4 OR ((t.kind='main')=?4 AND (t.updated_at_ms<?5 OR (t.updated_at_ms=?5 AND t.id>?3)))) ORDER BY (t.kind='main') DESC,t.updated_at_ms DESC,t.id LIMIT ?6")?
        .query_map(params![bot.to_string(), who.sender, after.as_ref().map(|v| v.thread.to_string()), after.as_ref().map(|v| v.main), after.as_ref().map(|v| v.updated_at_ms), count+1], |r| r.get(0))?
        .collect::<Result<Vec<String>,_>>()?;
    let (items, more) = threads(c, who, keys, count)?;
    let next = if more {
        items.last().map(|thread| ConversationCursor {
            main: thread.kind == "main",
            updated_at_ms: thread.updated_at_ms,
            thread: thread.id,
        })
    } else {
        None
    };
    value(serde_json::json!({"items":items,"next":next}))
}
pub(super) fn rooms(
    c: &Connection,
    who: &Person,
    workspace: &str,
    after: Option<Uuid>,
    count: u16,
) -> Result<Value, Error> {
    let count = limit(count)?;
    let keys = c
        .prepare(concat!(
            "SELECT t.id FROM room_floor rf JOIN threads t ON t.id=rf.thread
         LEFT JOIN bots b ON b.id=t.bot JOIN participants p ON p.thread=t.id
         WHERE COALESCE(b.owner,rf.owner)=?1 AND ",
            bot_workspace!(listed_or_room),
            "
           AND rf.owner=?1 AND rf.workspace_id=json_extract(?2,'$[0]') AND t.lifecycle<>'trashed'
           AND ",
            bot_workspace!(assignment "t.id"),
            "
           AND p.kind='person' AND p.participant=?3 AND (?4 IS NULL OR t.id>?4)
         ORDER BY t.id LIMIT ?5"
        ))?
        .query_map(
            params![
                who.owner,
                workspace,
                who.sender,
                after.map(|id| id.to_string()),
                count + 1
            ],
            |r| r.get(0),
        )?
        .collect::<Result<Vec<_>, _>>()?;
    let (items, more) = threads(c, who, keys, count)?;
    let next = items.last().filter(|_| more).map(|item| item.id);
    value(serde_json::json!({"items":items,"next":next}))
}
pub(super) fn trashed(
    c: &Connection,
    who: &Person,
    workspace: &str,
    after: Option<Uuid>,
    count: u16,
) -> Result<Value, Error> {
    let count = limit(count)?;
    let keys = c.prepare(concat!("SELECT t.id FROM threads t LEFT JOIN bots b ON b.id=t.bot
         LEFT JOIN room_floor rf ON rf.thread=t.id JOIN participants p ON p.thread=t.id
         WHERE COALESCE(b.owner,rf.owner)=?1 AND ", bot_workspace!(listed_or_room), "
         AND (rf.thread IS NULL OR (rf.owner=?1 AND rf.workspace_id=json_extract(?2,'$[0]')))
         AND ", bot_workspace!(assignment "t.id"), "
         AND (t.lifecycle='trashed' OR (rf.thread IS NULL AND b.lifecycle='trashed'))
         AND p.kind='person' AND p.participant=?3 AND (?4 IS NULL OR t.id>?4) ORDER BY t.id LIMIT ?5"))?
        .query_map(params![who.owner, workspace, who.sender, after.map(|id|id.to_string()), count+1], |r| r.get(0))?
        .collect::<Result<Vec<String>,_>>()?;
    let (items, more) = threads(c, who, keys, count)?;
    let next = if more {
        items.last().map(|thread| thread.id)
    } else {
        None
    };
    value(serde_json::json!({"items":items,"next":next}))
}
/// Shared by the paged in-tab targets and the unpaged roster count. Neither
/// raw operation attention nor a nonblocking question invents Needs you.
pub(super) const ELIGIBLE: &str = concat!("WITH eligible AS (
 SELECT DISTINCT b.id AS bot,t.id AS thread,
 EXISTS(SELECT 1 FROM turns x WHERE x.thread=t.id AND x.bot=b.id AND x.state='needs_you'
   AND json_extract(CAST(x.details AS TEXT),'$.setup_failure') IS NULL
   AND NOT EXISTS(SELECT 1 FROM turns newer WHERE newer.thread=x.thread AND newer.bot=x.bot AND newer.generation>x.generation)) AS needs_you,
 EXISTS(SELECT 1 FROM turns x WHERE x.thread=t.id AND x.bot=b.id AND x.state='needs_you'
   AND json_extract(CAST(x.details AS TEXT),'$.setup_failure') IS NOT NULL
   AND NOT EXISTS(SELECT 1 FROM turns newer WHERE newer.thread=x.thread AND newer.bot=x.bot AND newer.generation>x.generation)) AS failed_start,
 (EXISTS(SELECT 1 FROM inbox i WHERE i.thread=t.id AND i.bot=b.id) OR
  EXISTS(SELECT 1 FROM turns x WHERE x.thread=t.id AND x.bot=b.id AND x.state IN ('queued','running','needs_you')
   AND NOT EXISTS(SELECT 1 FROM turns newer WHERE newer.thread=x.thread AND newer.bot=x.bot AND newer.generation>x.generation))) AS working
 FROM threads t JOIN participants pb ON pb.thread=t.id AND pb.kind='bot'
 JOIN bots b ON b.id=pb.participant WHERE b.owner=?1
 AND ", bot_workspace!(listed "b.access", "b.scope"), "
 AND b.lifecycle='active' AND t.lifecycle='active'
 AND NOT EXISTS (SELECT 1 FROM room_floor rf WHERE rf.thread=t.id
    AND (rf.owner<>?1 OR (rf.workspace_id<>json_extract(?2,'$[0]')
    AND (b.scope<>'profile' OR rf.workspace_id NOT IN (SELECT value FROM json_each(?2,'$[1]'))))))
 AND ", bot_workspace!(assignment "t.id"), "
 AND (t.kind='between_bots' OR EXISTS(SELECT 1 FROM participants p WHERE p.thread=t.id AND p.kind='person' AND p.participant=?3)))");

#[cfg(test)]
pub(super) fn activity(c: &Connection, who: &Person, workspace: Uuid) -> Result<Value, Error> {
    activity_page(
        c,
        who,
        &crate::membership::ReadAccess::from(Uuid::nil()).bind(workspace)?,
        None,
    )
}
pub(super) fn activity_page(
    c: &Connection,
    who: &Person,
    workspace: &str,
    after: Option<koru_ai_core::bots::BotActivityCursor>,
) -> Result<Value, Error> {
    let sql = format!(
        "{ELIGIBLE}, activity AS (
         SELECT bot,thread,needs_you,failed_start,NULL AS room_title FROM eligible WHERE working
         UNION ALL
         SELECT NULL,t.id,0,0,substr(t.title,1,160) FROM threads t
         LEFT JOIN bots b ON b.id=t.bot LEFT JOIN room_floor rf ON rf.thread=t.id
         WHERE rf.thread IS NOT NULL AND rf.owner=?1 AND rf.workspace_id=json_extract(?2,'$[0]') AND t.lifecycle='active'
           AND COALESCE(b.owner,rf.owner)=?1 AND {} AND {}
           AND EXISTS(SELECT 1 FROM participants p WHERE p.thread=t.id AND p.kind='person' AND p.participant=?3)
           AND NOT EXISTS(SELECT 1 FROM eligible e WHERE e.thread=t.id AND e.working))
         SELECT bot,thread,needs_you,failed_start,room_title FROM activity
         WHERE ?5 IS NULL OR COALESCE(bot,'')>COALESCE(?4,'')
            OR (bot IS ?4 AND thread>?5)
         ORDER BY bot,thread LIMIT 201", bot_workspace!(listed_or_room), bot_workspace!(assignment "t.id")
    );
    let mut statement = c.prepare(&sql)?;
    let mut rows = statement
        .query_map(
            params![
                who.owner,
                workspace,
                who.sender,
                after.and_then(|v| v.bot.map(|b|b.to_string())),
                after.map(|v| v.thread.to_string())
            ],
            |r| {
                Ok((
                    r.get::<_, Option<String>>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, bool>(2)?,
                    r.get::<_, bool>(3)?,
                    r.get::<_, Option<String>>(4)?,
                ))
            },
        )?
        .map(|row| {
            let (bot, thread, needs_you, failed_start,room_title) = row?;
            Ok(serde_json::json!({"bot":bot.map(id).transpose()?,"thread":id(thread)?,"needs_you":needs_you,"failed_start":failed_start,"room_title":room_title}))
        })
        .collect::<Result<Vec<Value>, Error>>()?;
    let truncated = rows.len() > 200;
    rows.truncate(200);
    let next = if truncated {
        rows.last()
            .map(|v| serde_json::json!({"bot":v["bot"],"thread":v["thread"]}))
    } else {
        None
    };
    value(serde_json::json!({"items":rows,"truncated":truncated,"next":next}))
}

/// Where a page of artifacts continues: after this one, newest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ArtifactCursor {
    pub saved_at_ms: i64,
    pub id: Uuid,
}

/// One thing a Bot made, as its output recorded it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Artifact {
    pub id: Uuid,
    pub kind: String,
    pub document: Option<Uuid>,
    pub workspace: Option<Uuid>,
    pub title: String,
    pub saved_at_ms: i64,
    /// The Routine whose run made it; absent for a conversation.
    pub routine: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ArtifactPage {
    pub items: Vec<Artifact>,
    pub next: Option<ArtifactCursor>,
}

/// **What a Bot has made** (2026-11-24): its outputs in every conversation
/// outside Trash, newest first, each with the Routine that made it.
///
/// **One row a thing, not one a save** (Steven, 2026-11-25: "Why is scout
/// producing state artifacts?"). A Bot that keeps a page of its own notes
/// edits it on every run, and every edit is an output; listing each one
/// filled the list with fourteen rows of one page. A page is listed once,
/// at its latest save — its title as that save left it, and the Routine
/// that saved it last. An output that names no document stays a row of its
/// own.
/// **An output that is not one of its Bot's own pages** (Steven,
/// 2026-11-25: "The bots own pages shouldn't appear in artifacts they are
/// internal, we will expose them differently"): its Role, Memory and
/// Knowledge pages. A condition on an `outputs` row named `o`.
pub(super) const NOT_OWN_PAGE: &str = "NOT EXISTS(SELECT 1 FROM bots own WHERE own.id=o.bot AND json_extract(CAST(o.reference AS TEXT),'$.document') IN (SELECT own.role_page UNION ALL SELECT own.memory_page UNION ALL SELECT value FROM json_each(CAST(own.knowledge_pages AS TEXT))))";

pub(super) fn artifacts(
    c: &Connection,
    who: &Person,
    bot: Uuid,
    before: Option<ArtifactCursor>,
    limit: u16,
) -> Result<ArtifactPage, Error> {
    if !(1..=100).contains(&limit) {
        return Err(Error::InvalidRequest);
    }
    crate::messages::authorize_bot(c, who, bot)?;
    let rows = c
        .prepare(&format!(
            "WITH saved AS (
               SELECT o.id,o.kind,CAST(o.reference AS TEXT) AS reference,
               COALESCE(json_extract(CAST(o.reference AS TEXT),'$.confirmed_at_ms'),m.accepted_at_ms,0) AS at,
               (SELECT r.name FROM routines r WHERE r.thread=o.thread) AS routine,
               COALESCE(json_extract(CAST(o.reference AS TEXT),'$.document'),o.id) AS thing
               FROM outputs o JOIN threads t ON t.id=o.thread LEFT JOIN messages m ON m.id=o.message
               WHERE o.bot=?1 AND t.lifecycle<>'trashed' AND {NOT_OWN_PAGE}
             ), latest AS (
               SELECT *,ROW_NUMBER() OVER (PARTITION BY thing ORDER BY at DESC,id) AS rank FROM saved
             )
             SELECT id,kind,reference,at,routine FROM latest
             WHERE rank=1 AND (?2 IS NULL OR at<?2 OR (at=?2 AND id>?3))
             ORDER BY at DESC,id LIMIT ?4",
        ))?
        .query_map(
            params![
                bot.to_string(),
                before.map(|b| b.saved_at_ms),
                before.map(|b| b.id.to_string()),
                i64::from(limit) + 1
            ],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, Option<String>>(4)?,
                ))
            },
        )?
        .collect::<Result<Vec<_>, _>>()?;
    let more = rows.len() > usize::from(limit);
    let mut items = Vec::new();
    for (key, kind, reference, at, routine) in rows.into_iter().take(usize::from(limit)) {
        let reference: serde_json::Value =
            serde_json::from_str(&reference).map_err(|_| Error::StorageUnavailable)?;
        let uuid = |field: &str| {
            reference[field]
                .as_str()
                .and_then(|s| Uuid::parse_str(s).ok())
        };
        items.push(Artifact {
            id: Uuid::parse_str(&key).map_err(|_| Error::StorageUnavailable)?,
            kind,
            document: uuid("document"),
            workspace: uuid("workspace"),
            title: reference["title"].as_str().unwrap_or_default().to_owned(),
            saved_at_ms: at,
            routine,
        });
    }
    let next = more
        .then(|| {
            items.last().map(|a| ArtifactCursor {
                saved_at_ms: a.saved_at_ms,
                id: a.id,
            })
        })
        .flatten();
    Ok(ArtifactPage { items, next })
}
