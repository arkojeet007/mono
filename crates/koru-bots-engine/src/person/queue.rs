// SPDX-License-Identifier: MPL-2.0
//! The actor reads one immutable set of addresses. Only the requested
//! slice is hydrated. Badges and hidden listeners use these same keys.
use super::{Database, Error, Person, Uuid, id};
use crate::membership::bot_workspace;
use crate::{limits, routines::review};
use koru_ai_core::{WorkspaceId, bots::queue::*};
use rusqlite::{Connection, params};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

pub(super) mod history;

#[cfg(test)]
mod tests;

// Keep thread visibility aligned with messages::authorize_thread. A
// between-Bots exchange belongs to its owner even before they intervene.
// A room survives the loss of its lead, including an archived original Bot.
// Only profile_cards can supply the third bind element. It selects every
// eligible home and Room once in the same query, including leadless pauses.
pub(super) const VISIBLE: &str = concat!(
    "WITH active AS MATERIALIZED (
 SELECT id,scope FROM bots WHERE owner=?1 AND lifecycle='active'
 AND (",
    bot_workspace!(listed "access", "scope"),
    " OR (json_extract(?2,'$[2]') IS 1 AND ",bot_workspace!(home "access")," IN (SELECT value FROM json_each(?2,'$[1]'))))
), visible AS (
 SELECT th.id,rf.thread IS NOT NULL AS room,
        rf.thread IS NULL OR rf.workspace_id=json_extract(?2,'$[0]') OR json_extract(?2,'$[2]') IS 1 AS local
 FROM threads th LEFT JOIN bots b ON b.id=th.bot
 LEFT JOIN room_floor rf ON rf.thread=th.id
 WHERE th.lifecycle='active' AND COALESCE(b.owner,rf.owner)=?1
 AND ((rf.thread IS NULL AND th.bot IN (SELECT id FROM active))
      OR (rf.owner=?1 AND (rf.workspace_id=json_extract(?2,'$[0]')
          OR (rf.workspace_id IN (SELECT value FROM json_each(?2,'$[1]')) AND (json_extract(?2,'$[2]') IS 1 OR EXISTS(
              SELECT 1 FROM participants pm JOIN active a ON a.id=pm.participant
              WHERE pm.thread=th.id AND pm.kind='bot' AND a.scope='profile'))))))
 AND (th.kind='between_bots' OR EXISTS(SELECT 1 FROM participants p
      WHERE p.thread=th.id AND p.kind='person' AND p.participant=?3))
 AND ",
    bot_workspace!(assignment "th.id"),
    "
)"
);

// The pause target follows messages::room::queue_target, including the
// recipient ordinal for a single message addressed to several Bots.
const SET: &str = ", latest AS MATERIALIZED (
 SELECT t.id,t.thread,t.bot,t.created_at_ms,t.generation,v.room,r.id AS routine,r.importance,
 json_extract(CAST(t.details AS TEXT),'$.setup_failure') IS NOT NULL AS failure FROM turns t
 JOIN visible v ON v.id=t.thread JOIN active b ON b.id=t.bot
 JOIN participants p ON p.thread=t.thread AND p.participant=t.bot AND p.kind='bot'
 LEFT JOIN routines r ON r.thread=t.thread AND r.bot=t.bot
 WHERE (v.local OR b.scope='profile') AND t.state='needs_you' AND t.stopped=0 AND NOT EXISTS(
     SELECT 1 FROM turns n WHERE n.thread=t.thread AND n.bot=t.bot AND n.generation>t.generation)
)
SELECT 'question',q.id,t.thread,t.bot,t.room,t.routine,t.created_at_ms,t.generation,COALESCE(t.importance,'normal')
 FROM questions q JOIN latest t ON t.id=q.turn
 WHERE q.state='open' AND (json_extract(CAST(q.prompt AS TEXT),'$.kind')='approval'
 OR json_extract(CAST(q.prompt AS TEXT),'$.blocking')=1)
 AND NOT t.failure
UNION ALL
SELECT 'failure',t.id,t.thread,t.bot,t.room,NULL,t.created_at_ms,t.generation,'normal' FROM latest t
 WHERE t.failure
UNION ALL
SELECT 'pause',(SELECT i.id FROM inbox i JOIN messages m ON m.id=i.message
 JOIN obligations o ON o.id=i.id WHERE i.thread=rf.thread AND i.priority=1
 AND o.state IN ('owed','delivered')
 ORDER BY m.sequence,i.recipient_ordinal,i.id LIMIT 1),
 rf.thread,b.id,1,NULL,rf.updated_at_ms,NULL,'normal'
 FROM room_floor rf JOIN visible v ON v.id=rf.thread
 LEFT JOIN participants p ON p.thread=rf.thread AND p.participant=rf.lead_bot AND p.kind='bot'
 LEFT JOIN active b ON b.id=p.participant WHERE rf.paused_reason='hop_limit' AND (v.local OR b.scope='profile')
UNION ALL
SELECT 'result',o.id,r.thread,r.bot,0,r.id,m.accepted_at_ms,card.sequence,r.importance";

// Listing and clearing must agree about visible results, including those
// retained after a Routine was deleted. A captured boundary may itself
// have been handled in another window since the menu opened.
const RESULTS: &str = "
 FROM routine_occurrences o JOIN routines r ON r.id=o.routine
 JOIN visible v ON v.id=r.thread
 JOIN messages m ON m.id=o.reply AND m.thread=r.thread AND m.sender=r.bot
 JOIN messages card ON card.id=o.card AND card.kind='thread_reference'
    AND card.state='published' AND card.sender=r.bot
 JOIN threads main ON main.id=card.thread AND main.bot=r.bot AND main.kind='main'
 WHERE m.state='published' AND m.kind='words'";

/// A Bot's main chat sequences all of its Routine reference cards together.
/// Reading the boundary and applying the update share the receipt transaction.
pub(super) fn clear(
    db: &mut Database,
    who: &Person,
    command: Uuid,
    bot: Uuid,
    routine: Option<Uuid>,
    sequence: u64,
    now: i64,
) -> Result<crate::messages::Receipt<u64>, Error> {
    use crate::messages::{Receipt, authorize_bot, receipts};
    if command.is_nil() || sequence == 0 || sequence > i64::MAX as u64 {
        return Err(Error::InvalidRequest);
    }
    let digest = receipts::digest(
        "clear-routine-reviews-by-sequence",
        &(bot, routine, sequence),
    )?;
    let subject = who.receipt_subject();
    let tx = db.connection.transaction()?;
    authorize_bot(&tx, who, bot)?;
    // A profile listing never grants permission to clear. Bind only the
    // Bot's home in both the boundary check and the update.
    let home = super::read::bot(&tx, who, bot)?.definition.access.workspace;
    let workspace = crate::membership::ReadAccess::from(Uuid::nil()).bind(home.as_uuid())?;
    let bot_id = bot.to_string();
    let routine_id = routine.map(|id| id.to_string());
    let selection = " AND r.bot=?4 AND (?5 IS NULL OR r.id=?5)";
    let allowed = tx.query_row(
        &format!("{VISIBLE} SELECT EXISTS(SELECT 1 {RESULTS}{selection} AND card.sequence=?6)"),
        params![
            who.owner, workspace, who.sender, bot_id, routine_id, sequence
        ],
        |r| r.get::<_, bool>(0),
    )?;
    if !allowed {
        return Err(Error::NotAllowed);
    }
    if let Some(answer) = receipts::find(&tx, &subject, command, &digest)? {
        return Ok(Receipt {
            answer,
            replayed: true,
        });
    }
    let cleared = tx.execute(
        &format!(
            "{VISIBLE} UPDATE routine_occurrences SET review='skipped',reviewed_at_ms=?7
            WHERE review='pending' AND id IN
              (SELECT o.id {RESULTS}{selection} AND o.review='pending' AND card.sequence<=?6)"
        ),
        params![
            who.owner, workspace, who.sender, bot_id, routine_id, sequence, now
        ],
    )? as u64;
    if cleared > 0 {
        review::invalidate(&tx, bot, now)?;
    }
    receipts::save(&tx, &subject, command, &digest, &cleared, now)?;
    tx.commit()?;
    if cleared > 0 {
        tracing::info!(target:"koru_bots::queue",%bot,%command,cleared,"results cleared");
    }
    Ok(Receipt {
        answer: cleared,
        replayed: false,
    })
}

pub(super) fn authorize_result(
    db: &Database,
    who: &Person,
    workspace: WorkspaceId,
    occurrence: Uuid,
) -> Result<(), Error> {
    Scope::new(db, who, Uuid::nil(), workspace, None)?.check_gone(CardId::Result(occurrence))
}

pub(super) struct Scope<'a> {
    c: &'a Connection,
    #[cfg(all(windows, feature = "cloud-bot-preview"))]
    pods: BTreeMap<Uuid, &'a crate::cloud_inbox::Placed>,
    who: &'a Person,
    pub(super) workspace: String,
    pub(super) stamp: Stamp,
}

impl<'a> Scope<'a> {
    pub(super) fn new<'access>(
        db: &'a Database,
        who: &'a Person,
        boot: impl Into<crate::membership::ReadAccess<'access>>,
        workspace: WorkspaceId,
        cursor: Option<Stamp>,
    ) -> Result<Self, Error> {
        let access = boot.into();
        let membership = access
            .profile
            .map(|p| p.selection(&who.owner))
            .transpose()?;
        if workspace.as_uuid().is_nil()
            || cursor.is_some_and(|s| s.engine_boot != access.boot || s.membership != membership)
        {
            return Err(Error::InvalidRequest);
        }
        let workspace = access.bind(workspace.as_uuid())?;
        #[cfg(all(windows, feature = "cloud-bot-preview"))]
        let pods = {
            let mut pods = BTreeMap::new();
            if !db.cloud_inbox.is_empty() && who.sender == format!("person:{}", who.owner) {
                let mut active = db.connection.prepare_cached(&format!(
                    "{VISIBLE} SELECT a.id, t.id FROM active a JOIN threads t ON t.bot=a.id AND t.kind='main'"
                ))?;
                let mut rows = active.query(params![who.owner, workspace, who.sender])?;
                while let Some(row) = rows.next()? {
                    let bot = id(row.get(0)?)?;
                    if let Some(pod) = db.cloud_inbox.get(&bot)
                        && pod.route.owner.to_string() == who.owner
                        && pod.route.thread == id(row.get(1)?)?
                    {
                        pods.insert(bot, pod);
                    }
                }
            }
            pods
        };
        Ok(Self {
            c: &db.connection,
            #[cfg(all(windows, feature = "cloud-bot-preview"))]
            pods,
            who,
            workspace,
            stamp: Stamp {
                engine_boot: access.boot,
                membership,
                assign_summary_rev: db.assign_summary_rev(),
            },
        })
    }

    pub(super) fn allowed(&self, sql: &str, key: Uuid) -> Result<(), Error> {
        let allowed: bool = self
            .c
            .prepare_cached(&format!("{VISIBLE} SELECT EXISTS({sql})"))?
            .query_row(
                params![
                    self.who.owner,
                    self.workspace,
                    self.who.sender,
                    key.to_string()
                ],
                |r| r.get(0),
            )?;
        if allowed {
            Ok(())
        } else {
            Err(Error::NotAllowed)
        }
    }

    fn filter(&self, filter: Filter) -> Result<(), Error> {
        match filter {
            Filter::Bot(bot) | Filter::ListedBot(bot) | Filter::Chats(bot) => {
                self.allowed("SELECT 1 FROM active WHERE id=?4", bot)
            }
            Filter::Room(thread) => {
                self.allowed("SELECT 1 FROM visible WHERE room AND id=?4", thread)
            }
            #[cfg(all(windows, feature = "cloud-bot-preview"))]
            Filter::Routine(routine)
                if self
                    .pods
                    .values()
                    .any(|p| p.known_routines.contains(&routine)) =>
            {
                Ok(())
            }
            Filter::Routine(routine) => self.allowed(
                "SELECT 1 FROM routines r JOIN visible v ON v.id=r.thread WHERE r.id=?4",
                routine,
            ),
        }
    }

    // Never report a foreign card as simply gone. Consult retained records
    // only when the id was not found in this request's authorized set.
    fn check_gone(&self, key: CardId) -> Result<(), Error> {
        match key {
            CardId::Question(q) => self.allowed(
                "SELECT 1 FROM questions q JOIN turns t ON t.id=q.turn
                JOIN visible v ON v.id=t.thread JOIN active b ON b.id=t.bot
                WHERE (v.local OR b.scope='profile') AND q.id=?4",
                q,
            ),
            CardId::FailedStart { turn, .. } => self.allowed(
                "SELECT 1 FROM turns t JOIN visible v ON v.id=t.thread
                JOIN active b ON b.id=t.bot WHERE (v.local OR b.scope='profile') AND t.id=?4",
                turn,
            ),
            CardId::Pause { thread, target } => {
                self.allowed(
                    "SELECT 1 FROM visible v JOIN room_floor rf ON rf.thread=v.id
                    WHERE v.id=?4 AND (v.local OR EXISTS(SELECT 1 FROM active a JOIN participants p
                    ON p.participant=a.id AND p.kind='bot' AND p.thread=v.id
                    WHERE a.id=rf.lead_bot AND a.scope='profile'))",
                    thread,
                )?;
                if !self.c.query_row(
                    "SELECT EXISTS(SELECT 1 FROM obligations WHERE thread=?1 AND id=?2)",
                    params![thread.to_string(), target.to_string()],
                    |r| r.get::<_, bool>(0),
                )? {
                    return Err(Error::NotAllowed);
                }
                Ok(())
            }
            #[cfg(all(windows, feature = "cloud-bot-preview"))]
            CardId::Result(run)
                if self
                    .pods
                    .values()
                    .any(|p| p.gone.contains(&run) || p.results.items.contains_key(&run)) =>
            {
                Ok(())
            }
            CardId::Result(run) => self.allowed(
                "SELECT 1 FROM routine_occurrences o JOIN routines r ON r.id=o.routine
                JOIN visible v ON v.id=r.thread WHERE o.id=?4",
                run,
            ),
        }
    }

    pub(super) fn addresses(&self, filter: Option<Filter>) -> Result<Vec<Address>, Error> {
        if let Some(filter) = filter {
            self.filter(filter)?;
        }
        let mut query = self
            .c
            .prepare_cached(&format!("{VISIBLE}{SET}{RESULTS} AND o.review='pending'"))?;
        let mut rows = query.query(params![self.who.owner, self.workspace, self.who.sender])?;
        let mut items = Vec::new();
        while let Some(row) = rows.next()? {
            // A room paused without any work left does not need a card.
            let Some(key) = row.get::<_, Option<String>>(1)? else {
                continue;
            };
            let key = id(key)?;
            let thread = id(row.get(2)?)?;
            let bot = row.get::<_, Option<String>>(3)?.map(id).transpose()?;
            let room: bool = row.get(4)?;
            let routine = row.get::<_, Option<String>>(5)?.map(id).transpose()?;
            if !match filter {
                None => true,
                Some(Filter::Bot(b)) => bot == Some(b),
                Some(Filter::ListedBot(b)) => bot == Some(b) && !room,
                Some(Filter::Chats(b)) => bot == Some(b) && routine.is_none(),
                Some(Filter::Room(t)) => thread == t && room,
                Some(Filter::Routine(r)) => routine == Some(r),
            } {
                continue;
            }
            let card = match row.get::<_, String>(0)?.as_str() {
                "question" => CardId::Question(key),
                "failure" => CardId::FailedStart {
                    turn: key,
                    generation: row.get(7)?,
                },
                "pause" => CardId::Pause {
                    thread,
                    target: key,
                },
                "result" => CardId::Result(key),
                _ => return Err(Error::StorageUnavailable),
            };
            let order = Order {
                level: crate::routines::level(
                    row.get_ref(8)?
                        .as_str()
                        .map_err(|_| Error::StorageUnavailable)?,
                )?,
                to_read: matches!(card, CardId::Result(_)),
                at_ms: row.get(6)?,
                id: card,
            };
            #[cfg(all(windows, feature = "cloud-bot-preview"))]
            if order.to_read && bot.is_some_and(|id| self.pods.contains_key(&id)) {
                continue;
            }
            items.push(Address {
                order,
                thread,
                bot,
                room,
                routine,
                result_sequence: if order.to_read { row.get(7)? } else { None },
            });
        }
        #[cfg(all(windows, feature = "cloud-bot-preview"))]
        for (&bot, pod) in &self.pods {
            for item in pod.results.items.values() {
                if match filter {
                    None => true,
                    Some(Filter::Bot(b) | Filter::ListedBot(b)) => b == bot,
                    Some(Filter::Routine(r)) => r == item.routine,
                    Some(Filter::Room(_) | Filter::Chats(_)) => false,
                } {
                    items.push(pod.results.routines[&item.routine].address(bot, item));
                }
            }
        }
        items.sort_unstable_by_key(|a| a.order);
        Ok(items)
    }

    #[cfg(all(windows, feature = "cloud-bot-preview"))]
    pub(super) fn routine_title(&self, bot: Uuid, thread: Uuid) -> Option<&str> {
        self.pods
            .get(&bot)?
            .titles
            .get(&thread)
            .map(|(_, name)| name.as_str())
    }

    fn result(&self, address: Address) -> Option<&review::Item> {
        #[cfg(all(windows, feature = "cloud-bot-preview"))]
        if let CardId::Result(id) = address.order.id {
            return self.pods.get(&address.bot?)?.results.items.get(&id);
        }
        let _ = address;
        None
    }

    fn groups(
        &self,
        addresses: &[Address],
        requested: Option<&BTreeSet<Option<Uuid>>>,
    ) -> Result<BTreeMap<Option<Uuid>, Vec<Mark>>, Error> {
        // Include even empty groups. The last settlement must clear a
        // previous digest, and the first reply may precede the first card.
        let mut groups = BTreeMap::new();
        groups.insert(None, Vec::new());
        let mut bots = self
            .c
            .prepare_cached(&format!("{VISIBLE} SELECT id FROM active"))?;
        for bot in bots.query_map(
            params![self.who.owner, self.workspace, self.who.sender],
            |r| r.get(0),
        )? {
            groups.insert(Some(id(bot?)?), Vec::new());
        }
        if let Some(requested) = requested {
            if requested.iter().any(|g| !groups.contains_key(g)) {
                return Err(Error::NotAllowed);
            }
            groups.retain(|g, _| requested.contains(g));
        }
        for address in addresses {
            if let Some(group) = groups.get_mut(&address.bot) {
                group.push(Mark::Card(address.order.id));
            }
        }
        let mut query = self.c.prepare_cached(&format!(
            "{VISIBLE}
            SELECT b.id,v.id,
              (SELECT m.sequence FROM messages m WHERE m.thread=v.id AND m.sender=b.id
               AND m.kind='words' AND m.state='published' ORDER BY m.sequence DESC LIMIT 1)
            FROM visible v JOIN participants p ON p.thread=v.id AND p.kind='bot'
            JOIN active b ON b.id=p.participant WHERE v.local OR b.scope='profile'"
        ))?;
        let mut rows = query.query(params![self.who.owner, self.workspace, self.who.sender])?;
        while let Some(row) = rows.next()? {
            if let Some(position) = row.get::<_, Option<u64>>(2)?
                && let Some(group) = groups.get_mut(&Some(id(row.get(0)?)?))
            {
                group.push(Mark::Reply {
                    thread: id(row.get(1)?)?,
                    position,
                });
            }
        }
        for marks in groups.values_mut() {
            marks.sort_unstable();
        }
        Ok(groups)
    }
}

fn add(count: &mut Count, order: Order) {
    if order.to_read {
        count.to_read += 1;
    } else {
        count.to_answer += 1;
    }
}

#[derive(Default)]
struct RoutineTotals {
    count: Count,
    newest_ms: Option<i64>,
    through_sequence: Option<u64>,
}

impl RoutineTotals {
    fn details(
        &self,
        scope: &Scope<'_>,
        routine: Uuid,
        _bot: Option<Uuid>,
    ) -> Result<RoutineCount, Error> {
        #[cfg(all(windows, feature = "cloud-bot-preview"))]
        if let Some(bot) = _bot
            && let Some(meta) = scope
                .pods
                .get(&bot)
                .and_then(|p| p.results.routines.get(&routine))
        {
            return Ok(meta.count(bot, self.count.to_read, self.count.to_answer));
        }
        let c = scope.c;
        let mut query = c.prepare_cached(
            "SELECT bot,name,revision,enabled,deleted_at_ms IS NOT NULL,
               CASE WHEN enabled=1 THEN next_due_ms END FROM routines WHERE id=?1",
        )?;
        let mut rows = query.query([routine.to_string()])?;
        let r = rows.next()?.ok_or(Error::StorageUnavailable)?;
        Ok(RoutineCount {
            bot: id(r.get(0)?)?,
            share: RoutineShare {
                routine,
                name: r.get(1)?,
                revision: r.get(2)?,
                enabled: r.get(3)?,
                results: self.count.to_read,
                questions: self.count.to_answer,
                newest_ms: self.newest_ms.unwrap_or(0),
                next_due_ms: r.get(5)?,
            },
            deleted: r.get(4)?,
            through_sequence: self.through_sequence,
        })
    }
}

fn row(scope: &Scope<'_>, first: Address, count: u64) -> Result<Row, Error> {
    if let Some(item) = scope.result(first) {
        return Ok(Row {
            first,
            count,
            title: item.name.chars().take(128).collect(),
            preview: item.preview.chars().take(180).collect(),
        });
    }
    let c = scope.c;
    let (sql, key) = match first.order.id {
        CardId::Question(id) => (
            "SELECT substr(COALESCE(r.name,th.title),1,128),
             substr(COALESCE(json_extract(CAST(q.prompt AS TEXT),'$.questions[0].question'),
                    json_extract(CAST(q.prompt AS TEXT),'$.summary'),''),1,180)
             FROM questions q JOIN turns t ON t.id=q.turn JOIN threads th ON th.id=t.thread
             LEFT JOIN routines r ON r.thread=th.id WHERE q.id=?1",
            id,
        ),
        CardId::FailedStart { turn, .. } => (
            "SELECT substr(th.title,1,128),'' FROM turns t
             JOIN threads th ON th.id=t.thread WHERE t.id=?1",
            turn,
        ),
        CardId::Pause { thread, .. } => (
            "SELECT substr(title,1,128),'' FROM threads WHERE id=?1",
            thread,
        ),
        CardId::Result(run) => (
            "SELECT substr(r.name,1,128),
             substr(COALESCE(json_extract(CAST(m.payload AS TEXT),'$.body'),''),1,180)
             FROM routine_occurrences o JOIN routines r ON r.id=o.routine
             JOIN messages m ON m.id=o.reply WHERE o.id=?1",
            run,
        ),
    };
    Ok(c.prepare_cached(sql)?.query_row([key.to_string()], |r| {
        Ok(Row {
            first,
            count,
            title: r.get(0)?,
            preview: r.get(1)?,
        })
    })?)
}

pub(super) fn waiting<'access>(
    db: &Database,
    who: &Person,
    boot: impl Into<crate::membership::ReadAccess<'access>>,
    request: Waiting,
) -> Result<Rows, Error> {
    let started = Instant::now();
    let scope = Scope::new(
        db,
        who,
        boot,
        request.workspace,
        request.cursor.map(|c| c.stamp),
    )?;
    let addresses = scope.addresses(request.filter)?;
    let mut total = Count::default();
    let mut listed = Vec::<Listed>::new();
    let mut chips = BTreeMap::new();
    let mut routines = BTreeMap::<Uuid, RoutineTotals>::new();
    let mut through = BTreeMap::<Option<Uuid>, u64>::new();
    for address in &addresses {
        let Address {
            order,
            bot,
            room,
            thread,
            routine,
            result_sequence,
        } = *address;
        add(&mut total, order);
        let bot_chip = if room { None } else { bot };
        let room_chip = room.then_some(thread);
        let idx = *chips.entry((bot_chip, room_chip)).or_insert_with(|| {
            listed.push(Listed {
                bot: bot_chip,
                room: room_chip,
                count: Count::default(),
            });
            listed.len() - 1
        });
        add(&mut listed[idx].count, order);
        if let Some(routine) = routine {
            let totals = routines.entry(routine).or_default();
            add(&mut totals.count, order);
            if let Some(sequence) = result_sequence {
                totals.newest_ms = totals.newest_ms.max(Some(order.at_ms));
                totals.through_sequence = totals.through_sequence.max(Some(sequence));
                let upper = through.entry(bot).or_default();
                *upper = (*upper).max(sequence);
            }
        }
    }
    let groups = scope
        .groups(&addresses, None)?
        .into_iter()
        .map(|(bot, marks)| {
            Group::summarize(
                bot,
                marks,
                through.get(&bot).copied(),
                |hash: &mut blake3::Hasher, bytes| {
                    hash.update(bytes);
                },
                |hash| hash.finalize().to_hex().to_string(),
            )
        })
        .collect();

    let mut page = Rows {
        stamp: scope.stamp,
        total,
        groups,
        listed,
        routines: vec![],
        rows: vec![],
        next: None,
    };
    // Collapse results before applying the cursor. A Routine whose first
    // result was on the preceding page must not reappear.
    let mut seen = BTreeSet::new();
    let mut included = BTreeSet::new();
    // Reserve space for the envelope and largest cursor. Charge the
    // compulsory totals before accepting any rows or Routine metadata.
    let mut bytes = super::encode(&page)?.len() + 512;
    if bytes > limits::MAX_PAYLOAD_BYTES {
        return Err(Error::InputTooSmall);
    }
    for first in addresses {
        let count = if let (true, Some(routine)) = (first.order.to_read, first.routine) {
            if !seen.insert(routine) {
                continue;
            }
            routines[&routine].count.to_read
        } else {
            1
        };
        if request.cursor.is_some_and(|c| first.order <= c.after) {
            continue;
        }
        if page.rows.len() < 200 {
            let item = row(&scope, first, count)?;
            bytes += super::encode(&item)?.len() + 1;
            if let Some(id) = first.routine
                && included.insert(id)
            {
                let details = routines[&id].details(&scope, id, first.bot)?;
                bytes += super::encode(&details)?.len() + 1;
                if bytes <= limits::MAX_PAYLOAD_BYTES {
                    page.routines.push(details);
                }
            }
            if bytes <= limits::MAX_PAYLOAD_BYTES {
                page.rows.push(item);
                continue;
            }
        }
        let after = page.rows.last().ok_or(Error::InputTooSmall)?.first.order;
        page.next = Some(Cursor {
            stamp: scope.stamp,
            after,
        });
        break;
    }
    let elapsed_ms = started.elapsed().as_millis() as u64;
    if elapsed_ms >= 50 {
        tracing::info!(target:"koru_bots::queue",elapsed_ms,rows=page.rows.len(), "slow waiting read");
    }
    Ok(page)
}

pub(super) fn cards<'access>(
    db: &Database,
    who: &Person,
    boot: impl Into<crate::membership::ReadAccess<'access>>,
    request: WaitingCards,
) -> Result<Cards<review::Item>, Error> {
    if request.start.is_some() && request.cursor.is_some() {
        return Err(Error::InvalidRequest);
    }
    let scope = Scope::new(
        db,
        who,
        boot,
        request.workspace,
        request.cursor.map(|c| c.stamp),
    )?;
    card_page(scope, request)
}

/// One read across the person's profile. Only the engine constructs this
/// selection after validating the current turn and a live placement proof.
/// A continuation belongs to that same turn, profile and queue revision.
pub(crate) fn profile_cards(
    db: &Database,
    who: &Person,
    proof: &crate::membership::ProfileWorkspaces,
    turn: Uuid,
    cursor: Option<&str>,
) -> Result<serde_json::Value, Error> {
    let cursor: Option<Cursor> = cursor
        .map(|raw| {
            if raw.len() > 2048 {
                return Err(Error::InvalidRequest);
            }
            serde_json::from_str(raw).map_err(|_| Error::InvalidRequest)
        })
        .transpose()?;
    let workspace = WorkspaceId::from_uuid(proof.workspace);
    let mut scope = Scope::new(
        db,
        who,
        crate::membership::ReadAccess {
            boot: turn,
            profile: Some(proof),
        },
        workspace,
        cursor.map(|c| c.stamp),
    )?;
    if cursor.is_some_and(|c| c.stamp != scope.stamp) {
        return Err(Error::InvalidRequest);
    }
    scope.workspace = serde_json::to_string(&(proof.workspace, &proof.homes, true))
        .map_err(|_| Error::InvalidRequest)?;
    let page = card_page(
        scope,
        WaitingCards {
            workspace,
            cursor,
            start: None,
            filter: None,
            include_global: false,
        },
    )?;
    let next = page
        .next
        .map(|c| serde_json::to_string(&c))
        .transpose()
        .map_err(|_| Error::InvalidRequest)?;
    tracing::debug!(target:"koru_bots::scope",%turn,count=page.cards.len(),"read waiting cards");
    Ok(serde_json::json!({"cards":page.cards,"next":next}))
}

fn card_page(scope: Scope<'_>, request: WaitingCards) -> Result<Cards<review::Item>, Error> {
    let who = scope.who;
    let addresses = scope.addresses(request.filter)?;
    let mut page = Cards {
        stamp: scope.stamp,
        cards: Vec::<Card<review::Item>>::new(),
        next: None,
        gone: false,
    };
    let begin = if let Some(key) = request.start {
        if let Some(index) = addresses.iter().position(|a| a.order.id == key) {
            index
        } else {
            scope.check_gone(key)?;
            page.gone = true;
            tracing::info!(target:"koru_bots::queue",card=?key,"named card is gone");
            0
        }
    } else {
        request
            .cursor
            .map_or(0, |c| addresses.partition_point(|a| a.order <= c.after))
    };
    let mut bytes = super::encode(&page)?.len();
    for (offset, &address) in addresses[begin..].iter().enumerate() {
        if page.cards.len() == limits::MAX_REVIEW_PAGE_ENTRIES {
            break;
        }
        let item = match scope.result(address) {
            Some(item) => item.clone(),
            None => review::queue_item(scope.c, who, &address)?,
        };
        let card = Card { address, item };
        let next = (begin + offset + 1 < addresses.len()).then_some(Cursor {
            stamp: scope.stamp,
            after: address.order,
        });
        bytes += super::encode(&card)?.len() + usize::from(!page.cards.is_empty());
        // Include the cursor and allowance for the wire response wrapper.
        if bytes + super::encode(&next)?.len() + 32 > limits::MAX_PAGE_BYTES / 2 {
            if page.cards.is_empty() {
                return Err(Error::InputTooSmall);
            }
            break;
        }
        page.cards.push(card);
        page.next = next;
    }
    Ok(page)
}

pub(super) fn marks<'access>(
    db: &Database,
    who: &Person,
    boot: impl Into<crate::membership::ReadAccess<'access>>,
    request: Marks,
) -> Result<MarksPage, Error> {
    let scope = Scope::new(
        db,
        who,
        boot,
        request.workspace,
        request.cursor.map(|c| c.stamp),
    )?;
    let requested = request.groups.into_iter().collect::<BTreeSet<_>>();
    let groups = scope.groups(&scope.addresses(None)?, Some(&requested))?;
    let mut marks = groups
        .into_iter()
        .flat_map(|(bot, marks)| marks.into_iter().map(move |mark| GroupMark { bot, mark }))
        .filter(|m| request.cursor.is_none_or(|c| *m > c.after))
        .take(4097)
        .collect::<Vec<_>>();
    let next = if marks.len() > 4096 {
        marks.pop();
        Some(MarksCursor {
            stamp: scope.stamp,
            after: marks[4095],
        })
    } else {
        None
    };
    tracing::info!(target:"koru_bots::queue",groups=requested.len(),marks=marks.len(), "read hidden listener marks");
    Ok(MarksPage {
        stamp: scope.stamp,
        marks,
        next,
    })
}
