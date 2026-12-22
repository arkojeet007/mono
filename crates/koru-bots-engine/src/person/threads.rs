// SPDX-License-Identifier: MPL-2.0
//! Both lists use the queue's visibility and addresses. The ranking and the
//! treatment of Routine results differ, never the underlying waiting set.
use super::{
    Database, Error, MAX_COMMAND_BYTES, Person, Thread, Uuid, encode, id, queue, read, value,
};
use crate::references::{self, OriginColumns, ReferenceTarget};
use koru_ai_core::{WorkspaceId, bots::threads::*};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use std::{cmp::Reverse, collections::HashMap};

#[derive(Serialize, Deserialize)]
pub struct RankedConversations {
    pub view: RankedPage,
    pub items: Vec<(Thread, Row)>,
}

pub(super) fn references<'access>(
    db: &Database,
    who: &Person,
    boot: impl Into<crate::membership::ReadAccess<'access>>,
    workspace: WorkspaceId,
    targets: &[ReferenceTarget],
) -> Result<serde_json::Value, Error> {
    if targets.len() > references::MAX_REFERENCE_TARGETS {
        return Err(Error::InvalidRequest);
    }
    let scope = queue::Scope::new(db, who, boot, workspace, None)?;
    for target in targets {
        scope.allowed(
            "SELECT 1 FROM visible WHERE id=?4",
            target.thread().as_uuid(),
        )?;
    }
    let items = db.reference_summaries(who, targets)?;
    value(serde_json::json!({"stamp":scope.stamp,"items":items}))
}

// Questions and start failures each write a setup note. Use the newest
// message by sequence, even if time ran backwards since the previous one.
// Opening, renaming and settling can change updated_at_ms without a message.
const ROWS: &str = "
 SELECT t.id, t.bot, t.kind, t.title, v.room,
     COALESCE((SELECT m.accepted_at_ms FROM messages m
          WHERE m.thread=t.id AND m.kind<>'thread_reference'
          ORDER BY m.sequence DESC LIMIT 1), t.created_at_ms),
     (EXISTS(SELECT 1 FROM inbox i WHERE i.thread=t.id AND i.bot IN (SELECT id FROM active))
        OR EXISTS(SELECT 1 FROM turns x WHERE x.thread=t.id AND x.bot IN (SELECT id FROM active)
             AND x.state IN ('queued','running') AND x.stopped=0
             AND NOT EXISTS(SELECT 1 FROM turns n WHERE n.thread=x.thread
                   AND n.bot=x.bot AND n.generation>x.generation))),
     a.entity_kind,a.workspace_id,a.document_id,a.node_id,substr(a.title_snapshot,1,120),
     CASE WHEN ?6 AND ?4 IS NULL AND NOT v.room
          THEN (SELECT b.name FROM bots b WHERE b.id=t.bot AND b.owner=?1) END
 FROM visible v JOIN threads t ON t.id=v.id
 LEFT JOIN thread_assignments a ON a.thread=t.id AND a.owner=?1 AND
    (a.workspace_id=json_extract(?2,'$[0]') OR a.workspace_id IN (SELECT value FROM json_each(?2,'$[1]')))
 WHERE (?4 IS NULL OR EXISTS(SELECT 1 FROM participants p WHERE p.thread=t.id
            AND p.kind='bot' AND p.participant=?4))
   AND (t.kind<>'routine' OR EXISTS(SELECT 1 FROM messages m WHERE m.thread=t.id))
   AND (?5=0 OR (?5=1 AND a.thread IS NOT NULL) OR (?5=2 AND t.kind='routine'))";

fn rows(
    db: &Database,
    who: &Person,
    scope: &queue::Scope<'_>,
    bot: Option<Uuid>,
    filter: Filter,
    search: &str,
) -> Result<Vec<Row>, Error> {
    if let Some(bot) = bot {
        scope.allowed("SELECT 1 FROM active WHERE id=?4", bot)?;
    }
    let mut waiting = HashMap::new();
    for address in scope.addresses(None)? {
        let (answer, results) = waiting.entry(address.thread).or_insert((false, 0u64));
        if address.order.to_read {
            *results += 1;
        } else {
            *answer = true;
        }
    }
    let filter = match filter {
        Filter::All => 0,
        Filter::Assigned => 1,
        Filter::Routines => 2,
    };
    let c = &db.connection;
    let mut query = c.prepare_cached(&format!("{}{ROWS}", queue::VISIBLE))?;
    let mut matches = query.query(params![
        who.owner,
        scope.workspace,
        who.sender,
        bot.map(|b| b.to_string()),
        filter,
        !search.is_empty()
    ])?;
    let mut items = Vec::new();
    while let Some(row) = matches.next()? {
        let thread = id(row.get(0)?)?;
        let kind: String = row.get(2)?;
        let title = read::display_title(c, thread, row.get(3)?)?;
        #[cfg(all(windows, feature = "cloud-bot-preview"))]
        let title = if kind == "routine"
            && let Some(bot) = row.get::<_, Option<String>>(1)?.map(id).transpose()?
            && let Some(name) = scope.routine_title(bot, thread)
        {
            name.to_owned()
        } else {
            title
        };
        let title = if title.is_empty() {
            koru_ai_core::NEW_CHAT_TITLE.into()
        } else {
            title
        };
        if !search.is_empty()
            && !title.to_lowercase().contains(search)
            && !row
                .get::<_, Option<String>>(12)?
                .is_some_and(|name| name.to_lowercase().contains(search))
        {
            continue;
        }
        let room: bool = row.get(4)?;
        let (answer, result_count) = waiting.get(&thread).copied().unwrap_or_default();
        let state = if answer || (bot.is_none() && result_count > 0) {
            State::NeedsYou
        } else if row.get::<_, bool>(6)? {
            State::Working
        } else {
            State::Quiet
        };
        let activity_ms: i64 = row.get(5)?;
        let origin = OriginColumns::read(row, 7)?
            .map(OriginColumns::resolve)
            .transpose()?;
        items.push(Row {
            thread,
            bot: match bot {
                None if !room => row.get::<_, Option<String>>(1)?.map(id).transpose()?,
                _ => bot,
            },
            room,
            kind,
            title,
            state,
            activity_ms,
            result_count,
            origin,
            page_name: None,
            newest_reply: None,
        });
    }
    Ok(items)
}

fn selection(key: impl Serialize) -> Result<Uuid, Error> {
    let hash = blake3::hash(&encode(&key)?);
    Uuid::from_slice(&hash.as_bytes()[..16]).map_err(|_| Error::StorageUnavailable)
}

fn rank(key: Rank) -> (bool, State, Reverse<i64>, Uuid) {
    (!key.main, key.state, Reverse(key.activity_ms), key.thread)
}

// Account for commas, wrapper, counts, stamp and largest possible cursor.
const ENVELOPE: usize = 512;

pub(super) fn ranked<'access>(
    db: &Database,
    who: &Person,
    boot: impl Into<crate::membership::ReadAccess<'access>>,
    bot: Uuid,
    limit: u16,
    view: View,
) -> Result<RankedConversations, Error> {
    if limit == 0 || limit > koru_ai_core::bots::BOT_CHAT_PAGE_LIMIT {
        return Err(Error::InvalidRequest);
    }
    let scope = queue::Scope::new(db, who, boot, view.workspace, view.cursor.map(|c| c.stamp))?;
    let search = view.search.trim().to_lowercase();
    let selection = selection((view.workspace, bot, view.filter, &search))?;
    let mut all = rows(db, who, &scope, Some(bot), view.filter, &search)?;
    let total = all.len() as u64;
    all.sort_unstable_by_key(|r| rank(r.rank()));
    let start = view
        .cursor
        .filter(|c| c.selection == selection)
        .map_or(0, |c| {
            all.partition_point(|r| rank(r.rank()) <= rank(c.after))
        });
    let mut bytes = ENVELOPE;
    let mut items = Vec::new();
    for mut row in all
        .into_iter()
        .skip(start)
        .take(limit.min(PAGE_LIMIT) as usize)
    {
        row.newest_reply = references::newest_reply(&db.connection, &row.thread.to_string())?;
        let mut thread = read::thread(&db.connection, who, row.thread)?;
        thread.title = row.title.clone();
        let item = (thread, row);
        bytes += encode(&item)?.len() + 1;
        if bytes > MAX_COMMAND_BYTES {
            break;
        }
        items.push(item);
    }
    let stamp = scope.stamp;
    let next = if start + items.len() < total as usize {
        let after = items.last().ok_or(Error::InputTooSmall)?.1.rank();
        Some(RankCursor {
            stamp,
            after,
            selection,
        })
    } else {
        None
    };
    Ok(RankedConversations {
        items,
        view: RankedPage {
            stamp,
            total,
            next,
            selection,
        },
    })
}

pub(super) fn workspace<'access>(
    db: &Database,
    who: &Person,
    boot: impl Into<crate::membership::ReadAccess<'access>>,
    request: Threads,
) -> Result<Page, Error> {
    let scope = queue::Scope::new(
        db,
        who,
        boot,
        request.workspace,
        request.cursor.map(|c| c.stamp),
    )?;
    let search = request.search.trim().to_lowercase();
    let selection = selection((request.workspace, request.tab, &search))?;
    let mut all = rows(db, who, &scope, None, Filter::All, &search)?;
    let in_progress = all.iter().filter(|r| r.state == State::Working).count() as u64;
    if request.tab == Tab::InProgress {
        all.retain(|r| r.state == State::Working);
    }
    let total = all.len() as u64;
    all.sort_unstable_by_key(|r| (Reverse(r.activity_ms), r.thread));
    let start = request
        .cursor
        .filter(|c| c.selection == selection)
        .map_or(0, |c| {
            all.partition_point(|r| {
                (Reverse(r.activity_ms), r.thread) <= (Reverse(c.activity_ms), c.thread)
            })
        });
    let mut bytes = ENVELOPE;
    let mut items = Vec::new();
    for mut row in all.into_iter().skip(start).take(PAGE_LIMIT as usize) {
        row.newest_reply = references::newest_reply(&db.connection, &row.thread.to_string())?;
        bytes += encode(&row)?.len() + 1;
        if bytes > MAX_COMMAND_BYTES {
            break;
        }
        items.push(row);
    }
    let stamp = scope.stamp;
    let next = if start + items.len() < total as usize {
        let row = items.last().ok_or(Error::InputTooSmall)?;
        Some(Cursor {
            stamp,
            activity_ms: row.activity_ms,
            thread: row.thread,
            selection,
        })
    } else {
        None
    };
    Ok(Page {
        stamp,
        total,
        in_progress,
        next,
        items,
        selection,
    })
}
