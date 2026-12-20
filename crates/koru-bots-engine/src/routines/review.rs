// SPDX-License-Identifier: MPL-2.0
//! Review is a projection of retained occurrences, not a second result ledger.
use super::*;
use crate::limits::{
    MAX_REVIEW_PAGE_ENTRIES, MAX_ROUTINE_EXCERPT_BYTES, MAX_ROUTINE_RESULT_CHUNK_BYTES,
};
use crate::references::OriginColumns;
pub use koru_ai_core::bots::references::ReferenceOrigin as AssignmentOrigin;
use serde_json::{Value, json};

#[derive(Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Cursor {
    pub at_ms: i64,
    pub id: Uuid,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Item {
    pub occurrence: Uuid,
    pub routine: Uuid,
    pub name: String,
    pub card: Uuid,
    pub reply: Uuid,
    pub published_at_ms: i64,
    pub review: Option<String>,
    pub preview: String,
    pub truncated: bool,
    /// The Routine's revision now, for the card's *Run again* (2026-11-24).
    #[serde(default)]
    pub revision: u32,
    /// The card the Bot showed with this result, if it showed one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shown_card: Option<koru_ai_core::bots::ResultCard>,
    /// **A question the Bot asked during a Routine run or another conversation**,
    /// in the queue beside the results so the person can find and answer it.
    /// Such an item's `occurrence` is the question's id, `review` is
    /// `"question"`, and it has no card or reply message yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question: Option<WaitingQuestion>,
    /// **A non-main conversation turn that could not start (`setup_failure`)**,
    /// in the queue so the person can retry, stop, or open that conversation.
    /// `occurrence` is the turn's id and `review` is `"failed_start"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed_start: Option<FailedStart>,
    /// The submitted assignment behind this conversation question or failed start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignment_origin: Option<AssignmentOrigin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room_hop_pause: Option<koru_ai_core::bots::references::RoomHopPause>,
}

/// An open question or approval waiting on the person.
#[derive(Clone, Serialize, Deserialize)]
pub struct WaitingQuestion {
    pub id: Uuid,
    /// The conversation where the question was asked.
    pub thread: Uuid,
    /// The question as the Bot asked it.
    pub prompt: Value,
    /// The Bot's session still listens; when not, the question can only be
    /// asked again from its conversation.
    pub provider_available: bool,
    /// The other Bot's name when this waits in a Bot-to-Bot conversation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer: Option<String>,
    /// The conversation's kind (`"routine"`, `"between_bots"`, `"conversation"`, `"branch"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_kind: Option<String>,
}

/// A non-main conversation turn that could not start (`setup_failure`).
#[derive(Clone, Serialize, Deserialize)]
pub struct FailedStart {
    pub turn: Uuid,
    pub generation: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<Uuid>,
    pub thread: Uuid,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_kind: Option<String>,
}

/// Open questions of the Bot's Routine runs whose turn waits on the person.
const WAITING_QUESTIONS: &str = "FROM questions q JOIN turns t ON t.id=q.turn
     JOIN routines r ON r.thread=t.thread AND r.bot=t.bot
     WHERE r.bot=?1 AND q.state='open' AND t.state='needs_you' AND t.stopped=0
     AND NOT EXISTS(SELECT 1 FROM turns n WHERE n.thread=t.thread AND n.bot=t.bot AND n.generation>t.generation)";

fn waiting_questions(
    c: &Connection,
    bot: Uuid,
    routine: Option<Uuid>,
    exact: Option<Uuid>,
) -> Result<Vec<Item>, Error> {
    let rows = c
        .prepare(&format!(
            "SELECT q.id,t.thread,q.prompt,t.created_at_ms,r.id,r.name,r.revision,
             EXISTS(SELECT 1 FROM credentials k JOIN workers w ON w.incarnation=t.worker_incarnation WHERE k.session=t.session AND k.revoked=0)
             {WAITING_QUESTIONS} AND (?2 IS NULL OR r.id=?2) AND (?3 IS NULL OR q.id=?3) ORDER BY t.created_at_ms DESC,q.id LIMIT 16"
        ))?
        .query_map(params![bot.to_string(), routine.map(|r| r.to_string()),exact.map(|q| q.to_string())], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Vec<u8>>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, u32>(6)?,
                r.get::<_, bool>(7)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut items = Vec::new();
    for row in rows {
        let question = id(row.0)?;
        let prompt: Value = decode(&row.2)?;
        let preview = prompt["questions"][0]["question"]
            .as_str()
            .or_else(|| prompt["summary"].as_str())
            .unwrap_or_default();
        let preview = prefix(preview, MAX_ROUTINE_EXCERPT_BYTES).to_owned();
        items.push(Item {
            occurrence: question,
            routine: id(row.4)?,
            name: row.5,
            card: Uuid::nil(),
            reply: Uuid::nil(),
            published_at_ms: row.3,
            review: Some("question".into()),
            truncated: false,
            preview,
            revision: row.6,
            shown_card: None,
            question: Some(WaitingQuestion {
                id: question,
                thread: id(row.1)?,
                prompt,
                provider_available: row.7,
                peer: None,
                thread_kind: Some("routine".into()),
            }),
            failed_start: None,
            assignment_origin: None,
            room_hop_pause: None,
        });
    }
    Ok(items)
}

/// Open questions and approvals of `bot` in active non-main, non-routine
/// conversations visible to `who` (Bot-to-Bot, private, and branched threads).
const CONVERSATION_QUESTIONS: &str = "FROM questions q JOIN turns t ON t.id=q.turn
     JOIN threads th ON th.id=t.thread
     JOIN participants pb ON pb.thread=th.id AND pb.kind='bot' AND pb.participant=t.bot
     LEFT JOIN thread_assignments ta ON ta.thread=th.id AND ta.draft=0 AND ta.owner=?3
     WHERE t.bot=?1 AND th.lifecycle='active' AND th.kind NOT IN ('main','routine')
     AND (th.kind='between_bots' OR EXISTS(SELECT 1 FROM participants p WHERE p.thread=th.id AND p.kind='person' AND p.participant=?2))
     AND q.state='open' AND t.state='needs_you' AND t.stopped=0
     AND json_extract(CAST(t.details AS TEXT),'$.setup_failure') IS NULL
     AND NOT EXISTS(SELECT 1 FROM turns n WHERE n.thread=t.thread AND n.bot=t.bot AND n.generation>t.generation)";

/// Active non-main conversations of `bot` visible to `who` whose latest turn
/// could not start (`setup_failure`).
const CONVERSATION_FAILED_STARTS: &str = "FROM turns t
     JOIN threads th ON th.id=t.thread
     JOIN participants pb ON pb.thread=th.id AND pb.kind='bot' AND pb.participant=t.bot
     LEFT JOIN thread_assignments ta ON ta.thread=th.id AND ta.draft=0 AND ta.owner=?3
     WHERE t.bot=?1 AND th.lifecycle='active' AND th.kind<>'main'
     AND (th.kind='between_bots' OR EXISTS(SELECT 1 FROM participants p WHERE p.thread=th.id AND p.kind='person' AND p.participant=?2))
     AND t.state='needs_you' AND t.stopped=0
     AND json_extract(CAST(t.details AS TEXT),'$.setup_failure') IS NOT NULL
     AND NOT EXISTS(SELECT 1 FROM turns n WHERE n.thread=t.thread AND n.bot=t.bot AND n.generation>t.generation)";

/// Keep an indexed equality on turns(thread,bot,generation) for a card
/// opened from a pill. A global queue page can omit that thread entirely.
fn conversation_filter(thread: Option<Uuid>) -> &'static str {
    if thread.is_some() {
        "AND t.thread=?4 AND ta.thread IS NOT NULL"
    } else {
        "AND ?4 IS NULL"
    }
}

const ROOM_HOP_PAUSES: &str = "FROM room_floor rf JOIN threads th ON th.id=rf.thread
    JOIN participants pb ON pb.thread=rf.thread AND pb.kind='bot' AND pb.participant=?1
    LEFT JOIN thread_assignments ta ON ta.thread=th.id AND ta.draft=0 AND ta.owner=rf.owner
    WHERE rf.owner=?3 AND th.lifecycle='active' AND rf.paused_reason='hop_limit'
      AND (?4 IS NULL OR rf.thread=?4)
      AND EXISTS(SELECT 1 FROM participants p WHERE p.thread=rf.thread AND p.kind='person' AND p.participant=?2)
      AND EXISTS(SELECT 1 FROM inbox i JOIN obligations o ON o.id=i.id
                 WHERE i.thread=rf.thread AND i.priority=1 AND o.state='owed')";

fn room_hop_pauses(
    c: &Connection,
    who: &Person,
    bot: Option<Uuid>,
    thread: Option<Uuid>,
) -> Result<Vec<Item>, Error> {
    let source = if bot.is_none() {
        // The workspace set already checked this exact room. A pause has
        // no Bot when the lead is absent or archived.
        "FROM room_floor rf JOIN threads th ON th.id=rf.thread
         LEFT JOIN thread_assignments ta ON ta.thread=th.id AND ta.draft=0 AND ta.owner=rf.owner
         WHERE rf.owner=?3 AND rf.thread=?4 AND ?1 IS NULL
         AND EXISTS(SELECT 1 FROM participants p WHERE p.thread=rf.thread AND p.kind='person' AND p.participant=?2)"
    } else {
        ROOM_HOP_PAUSES
    };
    let rows = c
        .prepare(&format!(
            "SELECT rf.thread,rf.hop_count,rf.hop_limit,rf.updated_at_ms,substr(th.title,1,256),
         ta.entity_kind,ta.workspace_id,ta.document_id,ta.node_id,substr(ta.title_snapshot,1,120)
         {source} ORDER BY rf.updated_at_ms DESC,rf.thread LIMIT 16"
        ))?
        .query_map(
            params![
                bot.map(|b| b.to_string()),
                who.sender,
                who.owner,
                thread.map(|id| id.to_string())
            ],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, u64>(1)?,
                    r.get::<_, u64>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, String>(4)?,
                    OriginColumns::read(r, 5)?,
                ))
            },
        )?
        .collect::<Result<Vec<_>, _>>()?;
    let mut items = Vec::new();
    for (thread, hop_count, hop_limit, at, name, origin) in rows {
        let thread = id(thread)?;
        let Some(target) = messages::room::pause_target(c, thread)? else {
            continue;
        };
        items.push(Item {
            occurrence: target,
            routine: Uuid::nil(),
            name,
            card: Uuid::nil(),
            reply: Uuid::nil(),
            published_at_ms: at,
            review: Some("room_hop_pause".into()),
            preview: String::new(),
            truncated: false,
            revision: 0,
            shown_card: None,
            question: None,
            failed_start: None,
            assignment_origin: origin.map(OriginColumns::resolve).transpose()?,
            room_hop_pause: Some(koru_ai_core::bots::references::RoomHopPause {
                thread,
                target,
                hop_count,
                hop_limit,
            }),
        });
    }
    Ok(items)
}

fn conversation_count(
    c: &Connection,
    who: &Person,
    bot: Uuid,
    thread: Option<Uuid>,
) -> Result<u64, Error> {
    let filter = conversation_filter(thread);
    Ok(c.query_row(
        &format!(
            "SELECT (SELECT count(*) {CONVERSATION_QUESTIONS} {filter}) +
                         (SELECT count(*) {CONVERSATION_FAILED_STARTS} {filter}) +
                         (SELECT count(*) {ROOM_HOP_PAUSES})"
        ),
        params![
            bot.to_string(),
            who.sender,
            who.owner,
            thread.map(|id| id.to_string())
        ],
        |r| r.get(0),
    )?)
}

fn conversation_questions(
    c: &Connection,
    who: &Person,
    bot: Uuid,
    thread: Option<Uuid>,
    exact: Option<Uuid>,
) -> Result<Vec<Item>, Error> {
    let (source, filter) = if exact.is_some() {
        ("FROM questions q JOIN turns t ON t.id=q.turn
          JOIN threads th ON th.id=t.thread
          LEFT JOIN thread_assignments ta ON ta.thread=th.id AND ta.draft=0 AND ta.owner=?3
          WHERE t.bot=?1 AND q.id=?4
          AND (th.kind='between_bots' OR EXISTS(SELECT 1 FROM participants p WHERE p.thread=th.id AND p.kind='person' AND p.participant=?2))", "")
    } else {
        (CONVERSATION_QUESTIONS, conversation_filter(thread))
    };
    let rows = c
        .prepare(&format!(
            "SELECT q.id,t.thread,q.prompt,t.created_at_ms,th.kind,th.title,
             (SELECT ob.name FROM participants op JOIN bots ob ON ob.id=op.participant
              WHERE op.thread=th.id AND op.kind='bot' AND op.participant<>?1
              ORDER BY ob.name LIMIT 1),
             EXISTS(SELECT 1 FROM credentials k JOIN workers w ON w.incarnation=t.worker_incarnation WHERE k.session=t.session AND k.revoked=0),
             ta.entity_kind,ta.workspace_id,ta.document_id,ta.node_id,substr(ta.title_snapshot,1,120)
             {source} {filter} ORDER BY t.created_at_ms DESC,q.id LIMIT 16"
        ))?
        .query_map(params![bot.to_string(), who.sender, who.owner, exact.or(thread).map(|id| id.to_string())], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Vec<u8>>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, Option<String>>(6)?,
                r.get::<_, bool>(7)?,
                OriginColumns::read(r, 8)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut items = Vec::new();
    for row in rows {
        let question = id(row.0)?;
        let prompt: Value = decode(&row.2)?;
        let preview = prompt["questions"][0]["question"]
            .as_str()
            .or_else(|| prompt["summary"].as_str())
            .unwrap_or_default();
        let preview = prefix(preview, MAX_ROUTINE_EXCERPT_BYTES).to_owned();
        let peer = row
            .6
            .filter(|name| !name.trim().is_empty())
            .filter(|_| row.4 == "between_bots");
        let name = peer.clone().unwrap_or_else(|| row.5.clone());
        items.push(Item {
            occurrence: question,
            routine: Uuid::nil(),
            name,
            card: Uuid::nil(),
            reply: Uuid::nil(),
            published_at_ms: row.3,
            review: Some("question".into()),
            truncated: false,
            preview,
            revision: 0,
            shown_card: None,
            question: Some(WaitingQuestion {
                id: question,
                thread: id(row.1)?,
                prompt,
                provider_available: row.7,
                peer,
                thread_kind: Some(row.4),
            }),
            failed_start: None,
            assignment_origin: row.8.map(OriginColumns::resolve).transpose()?,
            room_hop_pause: None,
        });
    }
    Ok(items)
}

fn conversation_failed_starts(
    c: &Connection,
    who: &Person,
    bot: Uuid,
    thread: Option<Uuid>,
    exact: Option<Uuid>,
) -> Result<Vec<Item>, Error> {
    let (source, filter) = if exact.is_some() {
        ("FROM turns t
          JOIN threads th ON th.id=t.thread
          LEFT JOIN thread_assignments ta ON ta.thread=th.id AND ta.draft=0 AND ta.owner=?3
          WHERE t.bot=?1 AND t.id=?4
          AND (th.kind='between_bots' OR EXISTS(SELECT 1 FROM participants p WHERE p.thread=th.id AND p.kind='person' AND p.participant=?2))", "")
    } else {
        (CONVERSATION_FAILED_STARTS, conversation_filter(thread))
    };
    let rows = c
        .prepare(&format!(
            "SELECT t.id,t.generation,t.worker_incarnation,t.session,t.thread,
             json_extract(CAST(t.details AS TEXT),'$.setup_failure'),t.created_at_ms,th.kind,th.title,
             (SELECT ob.name FROM participants op JOIN bots ob ON ob.id=op.participant
              WHERE op.thread=th.id AND op.kind='bot' AND op.participant<>?1
              ORDER BY ob.name LIMIT 1),
             ta.entity_kind,ta.workspace_id,ta.document_id,ta.node_id,substr(ta.title_snapshot,1,120)
             {source} {filter} ORDER BY t.created_at_ms DESC,t.id LIMIT 16"
        ))?
        .query_map(params![bot.to_string(), who.sender, who.owner, exact.or(thread).map(|id| id.to_string())], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, u64>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, Option<String>>(5)?,
                r.get::<_, i64>(6)?,
                r.get::<_, String>(7)?,
                r.get::<_, String>(8)?,
                r.get::<_, Option<String>>(9)?,
                OriginColumns::read(r, 10)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut items = Vec::new();
    for row in rows {
        let turn = id(row.0)?;
        let peer = row
            .9
            .filter(|name| !name.trim().is_empty())
            .filter(|_| row.7 == "between_bots");
        let name = peer.clone().unwrap_or_else(|| row.8.clone());
        let reason = row.5.unwrap_or_else(|| "provider".into());
        items.push(Item {
            occurrence: turn,
            routine: Uuid::nil(),
            name,
            card: Uuid::nil(),
            reply: Uuid::nil(),
            published_at_ms: row.6,
            review: Some("failed_start".into()),
            truncated: false,
            preview: String::new(),
            revision: 0,
            shown_card: None,
            question: None,
            failed_start: Some(FailedStart {
                turn,
                generation: row.1,
                worker: row.2.map(id).transpose()?,
                session: row.3.map(id).transpose()?,
                thread: id(row.4)?,
                reason,
                peer,
                thread_kind: Some(row.7),
            }),
            assignment_origin: row.10.map(OriginColumns::resolve).transpose()?,
            room_hop_pause: None,
        });
    }
    Ok(items)
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Page {
    pub bot: Uuid,
    pub count: u64,
    pub items: Vec<Item>,
    pub next: Option<Cursor>,
    /// **Each Routine's share of the whole queue** (Steven, 2026-11-24: "I
    /// have 308 events I won't be able to go through all of them"), for
    /// the count's menu: on a first page only, filtered or not.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub routines: Vec<RoutineShare>,
}

pub use koru_ai_core::bots::queue::RoutineShare;

/// Every Routine of `bot` with something waiting, most waiting first.
fn shares(c: &Connection, bot: Uuid) -> Result<Vec<RoutineShare>, Error> {
    let rows = c
        .prepare(&format!(
            "SELECT x.id,x.name,x.revision,x.enabled,
             (SELECT count(*) FROM routine_occurrences o WHERE o.routine=x.id AND o.review='pending'),
             (SELECT count(*) {WAITING_QUESTIONS} AND r.id=x.id),
             (SELECT max(m.accepted_at_ms) FROM routine_occurrences o JOIN messages m ON m.id=o.reply WHERE o.routine=x.id AND o.review='pending'),
             CASE WHEN x.enabled=1 THEN x.next_due_ms END
             FROM routines x WHERE x.bot=?1"
        ))?
        .query_map([bot.to_string()], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, u32>(2)?,
                r.get::<_, bool>(3)?,
                r.get::<_, u64>(4)?,
                r.get::<_, u64>(5)?,
                r.get::<_, Option<i64>>(6)?,
                r.get::<_, Option<i64>>(7)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut shares = rows
        .into_iter()
        .filter(|row| row.4 + row.5 > 0)
        .map(|row| {
            Ok(RoutineShare {
                routine: id(row.0)?,
                name: row.1,
                revision: row.2,
                enabled: row.3,
                results: row.4,
                questions: row.5,
                newest_ms: row.6.unwrap_or(0),
                next_due_ms: row.7,
            })
        })
        .collect::<Result<Vec<_>, Error>>()?;
    shares.sort_by(|a, b| {
        (b.results + b.questions)
            .cmp(&(a.results + a.questions))
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(shares)
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Detail {
    pub bot: Uuid,
    pub item: Item,
    pub text: String,
    pub offset: usize,
    pub next: Option<usize>,
    /// **What the person replied to this result** (2026-11-24), their
    /// first message anchored on its card, for the card read again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replied: Option<String>,
    /// **What the run took and spent** (Steven, 2026-12-03: the run's
    /// details at the end of the review's result), with the last chunk,
    /// where the page draws them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<koru_ai_core::bots::routines::RoutineRunReport>,
}

impl std::fmt::Debug for Item {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RoutineReview(<redacted>)")
    }
}

pub(crate) fn prefix(text: &str, bound: usize) -> &str {
    let mut end = bound.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn result(c: &Connection, bot: Uuid, key: Uuid) -> Result<(Item, String), Error> {
    let row = c
        .query_row(
            "SELECT r.id,r.name,o.card,o.reply,m.accepted_at_ms,o.review,m.payload,r.revision,
         (SELECT json_extract(CAST(t.details AS TEXT),'$.routine_card.\"'||o.id||'\"') FROM turns t WHERE t.reply_message=o.reply AND t.bot=r.bot)
         FROM routine_occurrences o JOIN routines r ON r.id=o.routine
         JOIN messages m ON m.id=o.reply AND m.thread=r.thread AND m.sender=r.bot
         JOIN messages card ON card.id=o.card AND card.kind='thread_reference' AND card.state='published' AND card.sender=r.bot
         JOIN threads main ON main.id=card.thread AND main.bot=r.bot AND main.kind='main'
         WHERE o.id=?1 AND r.bot=?2 AND m.kind='words' AND m.state='published'",
            params![key.to_string(), bot.to_string()],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get::<_, Vec<u8>>(6)?,
                    r.get::<_, u32>(7)?,
                    r.get::<_, Option<String>>(8)?,
                ))
            },
        )
        .optional()?
        .ok_or(Error::NotAllowed)?;
    let content: messages::Content = decode(&row.6)?;
    let preview = prefix(&content.body, MAX_ROUTINE_EXCERPT_BYTES).to_owned();
    Ok((
        Item {
            occurrence: key,
            routine: id(row.0)?,
            name: row.1,
            card: id(row.2)?,
            reply: id(row.3)?,
            published_at_ms: row.4,
            review: row.5,
            truncated: preview.len() < content.body.len(),
            preview,
            question: None,
            failed_start: None,
            assignment_origin: None,
            room_hop_pause: None,
            revision: row.7,
            // A card that no longer reads is left out; the words remain.
            shown_card: row
                .8
                .and_then(|card| serde_json::from_str(&card).ok())
                .filter(|card: &koru_ai_core::bots::ResultCard| card.validate().is_ok()),
        },
        content.body,
    ))
}

/// Build only a selected, already authorized address. The older per-Bot
/// page keeps its own filters, presentation and limits.
pub(crate) fn queue_item(
    c: &Connection,
    who: &Person,
    address: &koru_ai_core::bots::queue::Address,
) -> Result<Item, Error> {
    use koru_ai_core::bots::queue::CardId;
    let bot = || address.bot.ok_or(Error::StorageUnavailable);
    let mut items = match address.order.id {
        CardId::Result(run) => return result(c, bot()?, run).map(|r| r.0),
        CardId::Question(id) if address.routine.is_some() => {
            waiting_questions(c, bot()?, address.routine, Some(id))?
        }
        CardId::Question(id) => conversation_questions(c, who, bot()?, None, Some(id))?,
        CardId::FailedStart { turn, .. } => {
            conversation_failed_starts(c, who, bot()?, None, Some(turn))?
        }
        CardId::Pause { thread, .. } => room_hop_pauses(c, who, None, Some(thread))?,
    };
    items.pop().ok_or(Error::StorageUnavailable)
}

impl Database {
    /// Current questions, failed starts and Room pauses for this assignment.
    /// A conversation upgraded through AddParticipant without an assignment
    /// exposes only its own pause to participating Bots of the same owner.
    /// Check the target separately: a settled thread is an authorized empty
    /// queue, whereas a draft or an inaccessible conversation is refused.
    pub(crate) fn assignment_reviews(
        &self,
        who: &Person,
        bot: Uuid,
        thread: Uuid,
    ) -> Result<Page, Error> {
        let c = &self.connection;
        messages::authorize_bot(c, who, bot)?;
        messages::authorize_thread(c, who, thread)?;
        let submitted: bool = c.query_row(
            "SELECT EXISTS(SELECT 1 FROM threads t JOIN thread_assignments a ON a.thread=t.id
                WHERE t.id=?1 AND t.kind='conversation' AND t.lifecycle='active'
                AND (t.bot=?2 OR EXISTS(SELECT 1 FROM room_floor rf JOIN participants p ON p.thread=rf.thread
                    WHERE rf.thread=t.id AND p.kind='bot' AND p.participant=?2))
                AND a.draft=0 AND a.owner=?3)",
            params![thread.to_string(), bot.to_string(), who.owner],
            |r| r.get(0),
        )?;
        if !submitted {
            let upgraded: bool = c.query_row(
                "SELECT EXISTS(SELECT 1 FROM threads t JOIN room_floor rf ON rf.thread=t.id
                    JOIN participants p ON p.thread=t.id AND p.kind='bot'
                    WHERE t.id=?1 AND t.kind='conversation' AND t.lifecycle='active'
                      AND p.participant=?2 AND rf.owner=?3
                      AND NOT EXISTS(SELECT 1 FROM thread_assignments a WHERE a.thread=t.id))",
                params![thread.to_string(), bot.to_string(), who.owner],
                |r| r.get(0),
            )?;
            if !upgraded {
                return Err(Error::NotAllowed);
            }
            let items = room_hop_pauses(c, who, Some(bot), Some(thread))?;
            return Ok(Page {
                bot,
                count: items.len() as u64,
                items,
                next: None,
                routines: Vec::new(),
            });
        }
        let mut items = conversation_questions(c, who, bot, Some(thread), None)?;
        items.extend(conversation_failed_starts(c, who, bot, Some(thread), None)?);
        items.extend(room_hop_pauses(c, who, Some(bot), Some(thread))?);
        Ok(Page {
            bot,
            count: conversation_count(c, who, bot, Some(thread))?,
            items,
            next: None,
            routines: Vec::new(),
        })
    }

    pub fn routine_reviews(
        &self,
        who: &Person,
        bot: Uuid,
        before: Option<Cursor>,
    ) -> Result<Page, Error> {
        self.routine_reviews_of(who, bot, before, None)
    }

    /// The queue, or only what one Routine left in it (2026-11-24).
    pub fn routine_reviews_of(
        &self,
        who: &Person,
        bot: Uuid,
        before: Option<Cursor>,
        routine: Option<Uuid>,
    ) -> Result<Page, Error> {
        authorize(&self.connection, who, bot)?;
        let only = routine.map(|r| r.to_string());
        let results: u64 = self.connection.query_row(
            "SELECT count(*) FROM routine_occurrences o JOIN routines r ON r.id=o.routine WHERE r.bot=?1 AND o.review='pending' AND (?2 IS NULL OR r.id=?2)",
            params![bot.to_string(), only], |r| r.get(0))?;
        let asked: u64 = self.connection.query_row(
            &format!("SELECT count(*) {WAITING_QUESTIONS} AND (?2 IS NULL OR r.id=?2)"),
            params![bot.to_string(), only],
            |r| r.get(0),
        )?;
        let conversations = if routine.is_none() {
            conversation_count(&self.connection, who, bot, None)?
        } else {
            0
        };
        let count = results + asked + conversations;
        let keys = self
            .connection
            .prepare(
                "SELECT o.id FROM routine_occurrences o JOIN routines r ON r.id=o.routine
             JOIN messages m ON m.id=o.reply WHERE r.bot=?1 AND o.review='pending'
             AND (?2 IS NULL OR m.accepted_at_ms<?2 OR (m.accepted_at_ms=?2 AND o.id<?3))
             AND (?5 IS NULL OR r.id=?5)
             ORDER BY m.accepted_at_ms DESC,o.id DESC LIMIT ?4",
            )?
            .query_map(
                params![
                    bot.to_string(),
                    before.as_ref().map(|v| v.at_ms),
                    before.as_ref().map(|v| v.id.to_string()),
                    MAX_REVIEW_PAGE_ENTRIES + 1,
                    only
                ],
                |r| r.get::<_, String>(0),
            )?
            .collect::<Result<Vec<_>, _>>()?;
        let mut more = keys.len() > MAX_REVIEW_PAGE_ENTRIES;
        let mut leading = if before.is_none() {
            let mut items = waiting_questions(&self.connection, bot, routine, None)?;
            if routine.is_none() {
                items.extend(conversation_questions(
                    &self.connection,
                    who,
                    bot,
                    None,
                    None,
                )?);
                items.extend(room_hop_pauses(&self.connection, who, Some(bot), None)?);
                items.extend(conversation_failed_starts(
                    &self.connection,
                    who,
                    bot,
                    None,
                    None,
                )?);
            }
            items
        } else {
            vec![]
        };
        let mut page = Page {
            bot,
            count,
            // Questions and failed starts lead the first page: the Bot is
            // blocked until they are addressed.
            items: std::mem::take(&mut leading),
            next: None,
            routines: if before.is_none() {
                shares(&self.connection, bot)?
            } else {
                vec![]
            },
        };
        let questions = page.items.len();
        // Include framing/cursor and JSON escaping, not just raw preview bytes.
        for key in keys.into_iter().take(MAX_REVIEW_PAGE_ENTRIES) {
            page.items.push(result(&self.connection, bot, id(key)?)?.0);
            if encode(&page)?.len() + 256 > crate::limits::MAX_PAGE_BYTES / 2 {
                page.items.pop();
                more = true;
                break;
            }
        }
        if more && page.items.len() > questions {
            page.next = page.items.last().map(|v| Cursor {
                at_ms: v.published_at_ms,
                id: v.occurrence,
            });
            if page.next.is_none() {
                return Err(Error::InputTooSmall);
            }
        }
        Ok(page)
    }

    pub fn routine_review(
        &self,
        who: &Person,
        bot: Uuid,
        occurrence: Uuid,
        offset: usize,
    ) -> Result<Detail, Error> {
        authorize(&self.connection, who, bot)?;
        detail(&self.connection, bot, occurrence, offset)
    }

    pub fn skip_routine_review(
        &mut self,
        who: &Person,
        command: Uuid,
        bot: Uuid,
        occurrence: Uuid,
        now: i64,
    ) -> Result<Receipt<Item>, Error> {
        self.settle_routine_review(who, command, bot, occurrence, false, now)
    }

    /// **Skip a waiting result, or say OK to it** (2026-11-23): either takes
    /// it out of the queue; OK (`done`) records it handled — seen, nothing
    /// to do — and Skip records it skipped.
    pub fn settle_routine_review(
        &mut self,
        who: &Person,
        command: Uuid,
        bot: Uuid,
        occurrence: Uuid,
        done: bool,
        now: i64,
    ) -> Result<Receipt<Item>, Error> {
        if command.is_nil() {
            return Err(Error::InvalidRequest);
        }
        let digest = if done {
            messages::receipts::digest("done-routine-review", &(bot, occurrence))?
        } else {
            messages::receipts::digest("skip-routine-review", &(bot, occurrence))?
        };
        let subject = who.receipt_subject();
        let tx = self.connection.transaction()?;
        authorize(&tx, who, bot)?;
        if let Some(answer) = messages::receipts::find(&tx, &subject, command, &digest)? {
            return Ok(Receipt {
                answer,
                replayed: true,
            });
        }
        result(&tx, bot, occurrence)?;
        let changed = tx.execute("UPDATE routine_occurrences SET review=?3,reviewed_at_ms=?2 WHERE id=?1 AND review='pending'",params![occurrence.to_string(),now,if done { "handled" } else { "skipped" }])?;
        if changed != 0 {
            invalidate(&tx, bot, now)?;
        }
        let answer = result(&tx, bot, occurrence)?.0;
        messages::receipts::save(&tx, &subject, command, &digest, &answer, now)?;
        tx.commit()?;
        Ok(Receipt {
            answer,
            replayed: false,
        })
    }
}

impl Database {
    /// Legacy clear by reply timestamp. New queue menus use the main-chat
    /// reference sequence in `person::queue::clear` to tolerate clock changes.
    pub fn clear_routine_reviews(
        &mut self,
        who: &Person,
        command: Uuid,
        bot: Uuid,
        routine: Option<Uuid>,
        through_ms: i64,
        now: i64,
    ) -> Result<Receipt<u64>, Error> {
        if command.is_nil() {
            return Err(Error::InvalidRequest);
        }
        let digest =
            messages::receipts::digest("clear-routine-reviews", &(bot, routine, through_ms))?;
        let subject = who.receipt_subject();
        let tx = self.connection.transaction()?;
        authorize(&tx, who, bot)?;
        if let Some(answer) = messages::receipts::find(&tx, &subject, command, &digest)? {
            return Ok(Receipt {
                answer,
                replayed: true,
            });
        }
        let cleared = tx.execute(
            "UPDATE routine_occurrences SET review='skipped',reviewed_at_ms=?4
             WHERE review='pending'
             AND routine IN (SELECT id FROM routines WHERE bot=?1 AND (?2 IS NULL OR id=?2))
             AND reply IN (SELECT id FROM messages WHERE accepted_at_ms<=?3)",
            params![
                bot.to_string(),
                routine.map(|r| r.to_string()),
                through_ms,
                now
            ],
        )? as u64;
        if cleared != 0 {
            invalidate(&tx, bot, now)?;
        }
        messages::receipts::save(&tx, &subject, command, &digest, &cleared, now)?;
        tx.commit()?;
        Ok(Receipt {
            answer: cleared,
            replayed: false,
        })
    }
}

/// **Clear waiting Routine cards when the person asks the Bot** (2026-12-10):
/// marks every pending Routine result of `bot` — or of one named `routine` —
/// skipped through `now`, leaving open questions and failed starts untouched.
/// The receipt digest omits `now` so retrying the same `command` id after
/// uncertainty replays the original cleared count cleanly.
pub(crate) fn clear_for_bot(
    db: &mut Database,
    who: &Person,
    command: Uuid,
    bot: Uuid,
    routine: Option<Uuid>,
    now: i64,
) -> Result<Value, Error> {
    if command.is_nil() {
        return Err(Error::InvalidRequest);
    }
    let digest = messages::receipts::digest("bot-clear-routine-reviews", &(bot, routine))?;
    let subject = who.receipt_subject();
    let tx = db.connection.transaction()?;
    authorize(&tx, who, bot)?;
    if let Some(answer) = messages::receipts::find(&tx, &subject, command, &digest)? {
        return Ok(answer);
    }
    if let Some(routine_id) = routine {
        let owned: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM routines WHERE id=?1 AND bot=?2)",
            params![routine_id.to_string(), bot.to_string()],
            |r| r.get(0),
        )?;
        if !owned {
            return Err(Error::NotAllowed);
        }
    }
    let cleared = tx.execute(
        "UPDATE routine_occurrences SET review='skipped',reviewed_at_ms=?3
         WHERE review='pending'
         AND routine IN (SELECT id FROM routines WHERE bot=?1 AND (?2 IS NULL OR id=?2))
         AND reply IN (SELECT id FROM messages WHERE accepted_at_ms<=?3)",
        params![bot.to_string(), routine.map(|r| r.to_string()), now],
    )? as u64;
    if cleared != 0 {
        invalidate(&tx, bot, now)?;
    }
    let answer = json!({"cleared": cleared, "routine": routine});
    messages::receipts::save(&tx, &subject, command, &digest, &answer, now)?;
    tx.commit()?;
    Ok(answer)
}

pub(crate) fn invalidate(c: &Connection, bot: Uuid, now: i64) -> Result<(), Error> {
    c.execute(
        "UPDATE threads SET updated_at_ms=MAX(updated_at_ms+1,?2) WHERE bot=?1 AND kind='main'",
        params![bot.to_string(), now],
    )?;
    Ok(())
}

pub(crate) fn detail(
    c: &Connection,
    bot: Uuid,
    occurrence: Uuid,
    offset: usize,
) -> Result<Detail, Error> {
    let (item, body) = result(c, bot, occurrence)?;
    if offset > body.len() || !body.is_char_boundary(offset) {
        return Err(Error::InvalidRequest);
    }
    let text = prefix(&body[offset..], MAX_ROUTINE_RESULT_CHUNK_BYTES).to_owned();
    let end = offset + text.len();
    let replied = if offset == 0 {
        c.query_row(
            "SELECT json_extract(CAST(m.payload AS TEXT),'$.body') FROM messages m
             JOIN messages card ON card.id=?1
             WHERE m.thread=card.thread AND m.kind='words' AND m.sender LIKE 'person:%'
             AND json_extract(CAST(m.payload AS TEXT),'$.in_reply_to')=?1
             ORDER BY m.sequence LIMIT 1",
            [item.card.to_string()],
            |r| r.get::<_, Option<String>>(0),
        )
        .optional()?
        .flatten()
        .map(|reply| prefix(&reply, MAX_ROUTINE_EXCERPT_BYTES).to_owned())
    } else {
        None
    };
    let next = (end < body.len()).then_some(end);
    let run = if next.is_none() {
        crate::routines::run_report(c, &item.reply.to_string())?
    } else {
        None
    };
    Ok(Detail {
        bot,
        item,
        text,
        offset,
        next,
        replied,
        run,
    })
}

/// A declaration belongs to the live turn, never to a later retry/replacement turn.
pub(crate) fn declare(
    db: &mut Database,
    turn: messages::Turn,
    bot: Uuid,
    command: Uuid,
    occurrence: Uuid,
    needs_person: bool,
    now: i64,
) -> Result<Value, Error> {
    if command.is_nil() {
        return Err(Error::InvalidRequest);
    }
    let digest =
        messages::receipts::digest("set-routine-attention", &(turn, occurrence, needs_person))?;
    let subject = format!("routine-attention:{}", turn.id);
    let tx = db.connection.transaction()?;
    let row = messages::turns::turn_row(&tx, turn)?;
    if row.1 != bot.to_string() {
        return Err(Error::NotAllowed);
    }
    if let Some(answer) = messages::receipts::find(&tx, &subject, command, &digest)? {
        return Ok(answer);
    }
    if row.2 != "running" {
        return Err(Error::StaleTurn);
    }
    if !eligible(&tx, occurrence, bot, &row.0, turn)? {
        return Err(Error::NotAllowed);
    }
    tx.execute("UPDATE turns SET details=CAST(json_set(CAST(details AS TEXT),?2,json(?3)) AS BLOB) WHERE id=?1",
        params![turn.id.to_string(),format!("$.routine_attention.\"{occurrence}\""),if needs_person { "true" } else { "false" }])?;
    let answer = json!({"occurrence":occurrence,"needs_person":needs_person});
    messages::receipts::save(&tx, &subject, command, &digest, &answer, now)?;
    tx.commit()?;
    Ok(answer)
}

/// The occurrence is the one this live turn is answering, still unanswered.
fn eligible(
    tx: &Connection,
    occurrence: Uuid,
    bot: Uuid,
    thread: &str,
    turn: messages::Turn,
) -> Result<bool, Error> {
    Ok(tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM routine_occurrences r JOIN routines s ON s.id=r.routine
         JOIN obligations o ON o.message=r.message AND o.bot=s.bot AND o.thread=s.thread
         JOIN delivery_obligations x ON x.obligation=o.id JOIN deliveries d ON d.id=x.delivery
         WHERE r.id=?1 AND s.bot=?2 AND s.thread=?3 AND r.reply IS NULL AND o.state='delivered'
         AND d.turn=?4 AND d.state='accepted')",
        params![
            occurrence.to_string(),
            bot.to_string(),
            thread,
            turn.id.to_string()
        ],
        |r| r.get(0),
    )?)
}

/// **A Routine result's card** (2026-11-24), kept on the live turn as its
/// attention is, keyed by occurrence, and read back from the turn that
/// published the result. A card always needs the person, so it declares
/// that too. The newest card for an occurrence wins.
pub(crate) fn show_card(
    db: &mut Database,
    turn: messages::Turn,
    bot: Uuid,
    command: Uuid,
    occurrence: Uuid,
    card: &koru_ai_core::bots::ResultCard,
    now: i64,
) -> Result<Value, Error> {
    if command.is_nil() {
        return Err(Error::InvalidRequest);
    }
    let digest = messages::receipts::digest("show-card", &(turn, occurrence, card))?;
    let subject = format!("routine-card:{}", turn.id);
    let tx = db.connection.transaction()?;
    let row = messages::turns::turn_row(&tx, turn)?;
    if row.1 != bot.to_string() {
        return Err(Error::NotAllowed);
    }
    if let Some(answer) = messages::receipts::find(&tx, &subject, command, &digest)? {
        return Ok(answer);
    }
    if row.2 != "running" {
        return Err(Error::StaleTurn);
    }
    if !eligible(&tx, occurrence, bot, &row.0, turn)? {
        return Err(Error::NotAllowed);
    }
    let card_json = serde_json::to_string(card).map_err(|_| Error::InvalidCard)?;
    tx.execute("UPDATE turns SET details=CAST(json_set(json_set(CAST(details AS TEXT),?2,json(?3)),?4,json('true')) AS BLOB) WHERE id=?1",
        params![turn.id.to_string(),format!("$.routine_card.\"{occurrence}\""),card_json,format!("$.routine_attention.\"{occurrence}\"")])?;
    let answer = json!({"occurrence":occurrence,"shown":true});
    messages::receipts::save(&tx, &subject, command, &digest, &answer, now)?;
    tx.commit()?;
    Ok(answer)
}

pub(crate) fn published(
    c: &Connection,
    turn: messages::Turn,
    occurrence: &str,
) -> Result<(), Error> {
    let bytes: Vec<u8> = c.query_row(
        "SELECT details FROM turns WHERE id=?1",
        [turn.id.to_string()],
        |r| r.get(0),
    )?;
    let details: Value = decode(&bytes)?;
    let required = details
        .get("routine_attention")
        .and_then(|v| v.get(occurrence))
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let review = if required { "pending" } else { "not_required" };
    c.execute(
        "UPDATE routine_occurrences SET review=?2 WHERE id=?1 AND review IS NULL",
        params![occurrence, review],
    )?;
    tracing::info!(
        target: "koru::bots",
        event = "routine.answered",
        occurrence,
        turn = %turn.id,
        review,
        declared = details.get("routine_attention").and_then(|v| v.get(occurrence)).is_some(),
    );
    Ok(())
}
