// SPDX-License-Identifier: MPL-2.0
//! Bounded navigation/output projection; no duplicate operation or file facts.
use std::collections::{HashMap, HashSet};

use super::*;
use rusqlite::{Connection, params, params_from_iter};
use serde_json::json;

struct RawCardRow {
    key: String,
    sequence: Option<u64>,
    message: String,
    kind: String,
    target: Option<String>,
    reference: Option<Vec<u8>>,
    orig_message: Option<String>,
}

fn placeholders(count: usize) -> String {
    let mut s = String::with_capacity(count.saturating_mul(2));
    for i in 0..count {
        if i > 0 {
            s.push(',');
        }
        s.push('?');
    }
    s
}

/// Resolve fallback placement sequence for outputs saved in another thread:
/// each takes the maximum message sequence in `thread` whose `accepted_at_ms`
/// is at or before the source message's `accepted_at_ms`, or `0` if none.
fn resolve_fallback_sequences(
    c: &Connection,
    thread_key: &str,
    rows: &mut [RawCardRow],
) -> Result<(), Error> {
    let mut missing_sources = Vec::new();
    let mut seen = HashSet::new();
    for row in rows.iter() {
        if row.sequence.is_none()
            && let Some(orig) = row.orig_message.as_ref()
            && seen.insert(orig.as_str())
        {
            missing_sources.push(orig.clone());
        }
    }
    if missing_sources.is_empty() {
        return Ok(());
    }
    let mut src_times: HashMap<String, i64> = HashMap::with_capacity(missing_sources.len());
    {
        let sql = format!(
            "SELECT id, accepted_at_ms FROM messages WHERE id IN ({})",
            placeholders(missing_sources.len())
        );
        let mut stmt = c.prepare(&sql)?;
        let iter = stmt.query_map(params_from_iter(missing_sources.iter()), |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        })?;
        for pair in iter {
            let (msg_id, ts) = pair?;
            src_times.insert(msg_id, ts);
        }
    }
    let mut running_max: Vec<(i64, u64)> = Vec::new();
    {
        let mut stmt = c.prepare(
            "SELECT accepted_at_ms, sequence FROM messages WHERE thread=?1 ORDER BY accepted_at_ms ASC, sequence ASC",
        )?;
        let iter = stmt.query_map([thread_key], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, u64>(1)?))
        })?;
        let mut max_seq = 0u64;
        for pair in iter {
            let (ts, seq) = pair?;
            max_seq = max_seq.max(seq);
            running_max.push((ts, max_seq));
        }
    }
    for row in rows.iter_mut() {
        if row.sequence.is_some() {
            continue;
        }
        let seq = row
            .orig_message
            .as_deref()
            .and_then(|msg_id| src_times.get(msg_id).copied())
            .and_then(|ts| {
                let idx = running_max.partition_point(|&(t, _)| t <= ts);
                idx.checked_sub(1).map(|i| running_max[i].1)
            })
            .unwrap_or(0);
        row.sequence = Some(seq);
    }
    Ok(())
}

pub(super) fn read(
    c: &Connection,
    who: &Person,
    thread: Uuid,
    after: Option<Uuid>,
) -> Result<Value, Error> {
    let current = read::thread(c, who, thread)?;
    let thread_key = thread.to_string();
    // Every UUID string is strictly greater than "", so `id > ?2` uses the
    // primary-key index seek on `outputs` and stops at 65 rows per branch.
    let after_key = after.map(|x| x.to_string()).unwrap_or_default();
    // Main is also the Bot's artifacts list. Other threads show their own
    // outputs and immutable copies. Every row retains the original output id.
    // An output saved in another conversation (a Routine run's document)
    // has no message here: it takes the place of the last message here
    // before it was saved, so it sits where it happened, not at the end
    // (2026-11-24).
    // A Bot's own pages are not its artifacts here either (2026-11-25).
    let mut rows = c
        .prepare(
            "SELECT m.id,m.sequence,m.id,'thread',json_extract(CAST(m.payload AS TEXT),'$.references[0].thread') \
             FROM messages m \
             WHERE m.thread=?1 AND m.kind='thread_reference' AND m.id>?2 \
             ORDER BY m.id LIMIT 65",
        )?
        .query_map(params![&thread_key, &after_key], |r| {
            Ok(RawCardRow {
                key: r.get(0)?,
                sequence: Some(r.get(1)?),
                message: r.get(2)?,
                kind: r.get(3)?,
                target: r.get(4)?,
                reference: None,
                orig_message: None,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let output_rows = c
        .prepare(&format!(
            "SELECT o.id,COALESCE(m.sequence,cp.sequence),COALESCE(m.id,cp.id,o.message),'output',o.reference,o.message \
             FROM outputs o \
             LEFT JOIN messages m ON m.id=o.message AND m.thread=?1 \
             LEFT JOIN (SELECT copied.id,copied.sequence,mc.source FROM message_copies mc JOIN messages copied ON copied.id=mc.message WHERE copied.thread=?1) cp ON cp.source=o.message \
             WHERE o.id>?2 AND (m.id IS NOT NULL OR cp.id IS NOT NULL OR (?3='main' AND EXISTS(SELECT 1 FROM participants p JOIN threads t ON t.id=p.thread WHERE p.thread=o.thread AND p.participant=?4 AND p.kind='bot' AND t.lifecycle<>'trashed'))) AND {} \
             ORDER BY o.id LIMIT 65",
            super::lists::NOT_OWN_PAGE
        ))?
        .query_map(
            params![&thread_key, &after_key, current.kind, current.bot.map(|b|b.to_string())],
            |r| {
                Ok(RawCardRow {
                    key: r.get(0)?,
                    sequence: r.get(1)?,
                    message: r.get(2)?,
                    kind: r.get(3)?,
                    target: None,
                    reference: r.get(4)?,
                    orig_message: Some(r.get(5)?),
                })
            },
        )?
        .collect::<Result<Vec<_>, _>>()?;
    rows.extend(output_rows);
    rows.sort_by(|a, b| a.key.cmp(&b.key));
    let more = rows.len() > 64;
    rows.truncate(64);
    resolve_fallback_sequences(c, &thread_key, &mut rows)?;

    // Batch per-page lookups across the <=64 returned thread cards instead of
    // repeating table scans once per card.
    let mut target_threads: HashMap<String, Thread> = HashMap::new();
    let mut target_bots: HashMap<Uuid, Bot> = HashMap::new();
    let mut unique_targets: Vec<String> = Vec::new();
    let mut card_keys: Vec<String> = Vec::new();
    for row in &rows {
        if let Some(target_key) = row.target.as_ref() {
            card_keys.push(row.key.clone());
            if !target_threads.contains_key(target_key) {
                let target = read::thread(c, who, id(target_key.clone())?)?;
                if let Some(bot) = target.bot
                    && !target_bots.contains_key(&bot)
                {
                    target_bots.insert(bot, read::bot(c, who, bot)?);
                }
                unique_targets.push(target.id.to_string());
                target_threads.insert(target_key.clone(), target);
            }
        }
    }

    let mut msg_counts: HashMap<String, u64> = HashMap::new();
    let mut out_counts: HashMap<String, u64> = HashMap::new();
    let mut dispatches_by_thread: HashMap<String, Vec<(Value, Option<Vec<u8>>)>> = HashMap::new();
    let mut routines_by_card: HashMap<
        (String, String),
        (String, String, i64, bool, String, Vec<u8>),
    > = HashMap::new();
    let mut blank_titles: HashMap<Uuid, String> = HashMap::new();

    if !unique_targets.is_empty() {
        let ph_targets = placeholders(unique_targets.len());
        {
            let sql = format!(
                "SELECT thread, count(*) FROM messages WHERE thread IN ({ph_targets}) AND kind='words' GROUP BY thread"
            );
            let mut stmt = c.prepare(&sql)?;
            for pair in stmt.query_map(params_from_iter(unique_targets.iter()), |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, u64>(1)?))
            })? {
                let (tid, count) = pair?;
                msg_counts.insert(tid, count);
            }
        }
        {
            let sql = format!(
                "SELECT thread, count(*) FROM outputs WHERE thread IN ({ph_targets}) GROUP BY thread"
            );
            let mut stmt = c.prepare(&sql)?;
            for pair in stmt.query_map(params_from_iter(unique_targets.iter()), |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, u64>(1)?))
            })? {
                let (tid, count) = pair?;
                out_counts.insert(tid, count);
            }
        }
        // The navigation reference alone names the thread's starter, not
        // the Bot being asked. Preserve the actual recipients and causal
        // turn so the UI can group a fan-out without guessing from prose.
        {
            let sql = format!(
                "SELECT m.thread,a.origin_turn,a.message,a.recipient,b.name,o.state,o.answered_by,r.payload,origin.reply_message,\
                 (SELECT t.id FROM turns t WHERE t.thread=m.thread AND t.bot=a.recipient AND t.state='needs_you' AND t.stopped=0 AND json_extract(CAST(t.details AS TEXT),'$.setup_failure') IS NOT NULL AND o.state IN ('owed','delivered') AND NOT EXISTS(SELECT 1 FROM turns newer WHERE newer.thread=t.thread AND newer.bot=t.bot AND newer.generation>t.generation)) \
                 FROM bot_dispatches a \
                 JOIN messages m ON m.id=a.message \
                 JOIN bots b ON b.id=a.recipient \
                 JOIN obligations o ON o.message=a.message AND o.bot=a.recipient \
                 LEFT JOIN turns origin ON origin.id=a.origin_turn AND origin.thread=a.origin_thread \
                 LEFT JOIN messages r ON r.id=o.answered_by AND r.thread=m.thread AND r.sender=a.recipient AND r.kind='words' AND r.state='published' AND o.state='answered' \
                 WHERE a.origin_thread=? AND m.thread IN ({ph_targets}) AND json_extract(CAST(m.payload AS TEXT),'$.references[0].kind') IS NOT 'room_handoff' \
                 ORDER BY m.thread,m.sequence,a.recipient"
            );
            let mut stmt = c.prepare(&sql)?;
            let mut args: Vec<&str> = Vec::with_capacity(1 + unique_targets.len());
            args.push(thread_key.as_str());
            args.extend(unique_targets.iter().map(String::as_str));
            for entry in stmt.query_map(params_from_iter(args.iter()), |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    json!({
                        "group": r.get::<_, String>(1)?,
                        "message": r.get::<_, String>(2)?,
                        "recipient": r.get::<_, String>(3)?,
                        "name": r.get::<_, String>(4)?,
                        "state": r.get::<_, String>(5)?,
                        "reply": r.get::<_, Option<String>>(6)?,
                        "origin_reply": r.get::<_, Option<String>>(8)?,
                        "stalled": r.get::<_, Option<String>>(9)?,
                    }),
                    r.get::<_, Option<Vec<u8>>>(7)?,
                ))
            })? {
                let (tid, dispatch, payload) = entry?;
                let list = dispatches_by_thread.entry(tid).or_default();
                if list.len() < 64 {
                    list.push((dispatch, payload));
                }
            }
        }
        // One completed occurrence, not the accumulated count of every
        // firing in this persistent Routine thread. The card id is the
        // durable publication link, so later replies cannot replace it.
        if !card_keys.is_empty() {
            let ph_cards = placeholders(card_keys.len());
            let sql = format!(
                "SELECT r.card,s.thread,s.id,r.id,r.occurrence_ms,r.manual,m.id,m.payload \
                 FROM routine_occurrences r \
                 JOIN routines s ON s.id=r.routine \
                 JOIN messages m ON m.id=r.reply AND m.thread=s.thread AND m.sender=s.bot AND m.kind='words' AND m.state='published' \
                 WHERE r.card IN ({ph_cards}) AND r.state='answered'"
            );
            let mut stmt = c.prepare(&sql)?;
            for entry in stmt.query_map(params_from_iter(card_keys.iter()), |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    (
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, i64>(4)?,
                        r.get::<_, bool>(5)?,
                        r.get::<_, String>(6)?,
                        r.get::<_, Vec<u8>>(7)?,
                    ),
                ))
            })? {
                let (card_key, tid, detail) = entry?;
                routines_by_card.entry((card_key, tid)).or_insert(detail);
            }
        }
    }

    let mut items = vec![];
    let mut next = None;
    // Fan-out can produce many dispatches per card. Bound the entire page's
    // returned prose as well as each individual preview; exhausted excerpts
    // retain their identity and continuation link with `truncated: true`.
    let mut reply_bytes_left = 256 * 1024;
    for row in rows {
        let sequence = row.sequence.unwrap_or(0);
        next = Some(id(row.key.clone())?);
        let mut card = json!({"id":row.key,"sequence":sequence,"message":row.message,"kind":row.kind,"title":"","thread":null,"bot":null,"bot_name":"","workspace":null,"document":null,"messages":0,"outputs":0,"state":""});
        if let Some(target_key) = row.target {
            let target = &target_threads[&target_key];
            let target_id_key = target.id.to_string();
            card["thread"] = json!(target.id);
            card["bot"] = json!(target.bot);
            if let Some(bot) = target.bot {
                card["bot_name"] = json!(target_bots[&bot].definition.name);
            }
            card["title"] = json!(target.title);
            if card["title"] == "" {
                let title = match blank_titles.get(&target.id) {
                    Some(title) => title.clone(),
                    None => {
                        let names = c
                            .prepare("SELECT b.name FROM participants p JOIN bots b ON b.id=p.participant WHERE p.thread=?1 AND p.kind='bot' ORDER BY b.id LIMIT 3")?
                            .query_map([&target_id_key], |r| r.get::<_, String>(0))?
                            .collect::<Result<Vec<_>, _>>()?;
                        let mut title =
                            names.iter().take(2).cloned().collect::<Vec<_>>().join(", ");
                        if names.len() > 2 {
                            title.push_str(", …");
                        }
                        blank_titles.insert(target.id, title.clone());
                        title
                    }
                };
                card["title"] = json!(title);
            }
            card["state"] = json!(target.lifecycle);
            card["messages"] = json!(msg_counts.get(&target_id_key).copied().unwrap_or(0));
            card["outputs"] = json!(out_counts.get(&target_id_key).copied().unwrap_or(0));
            let dispatches = dispatches_by_thread
                .get(&target_id_key)
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .map(|(mut dispatch, payload)| {
                    if let Some(payload) = payload {
                        let content: crate::messages::Content = decode(&payload)?;
                        let message = koru_ai_core::MessageId::from_uuid(id(dispatch["reply"]
                            .as_str()
                            .ok_or(Error::StorageUnavailable)?
                            .to_owned())?);
                        if let Some(mut preview) =
                            koru_ai_core::bots::BotReplyPreview::new(message, &content.body)
                        {
                            if preview.markdown.len() > reply_bytes_left {
                                let mut end = reply_bytes_left;
                                while !preview.markdown.is_char_boundary(end) {
                                    end -= 1;
                                }
                                preview.markdown.truncate(end);
                                preview.truncated = true;
                            }
                            reply_bytes_left -= preview.markdown.len();
                            dispatch["preview"] = json!(preview);
                        }
                    }
                    Ok(dispatch)
                })
                .collect::<Result<Vec<_>, Error>>()?;
            card["dispatches"] = json!(dispatches);
            if let Some((routine, occurrence, at_ms, manual, reply, payload)) =
                routines_by_card.get(&(row.key.clone(), target_id_key))
            {
                let content: crate::messages::Content = decode(payload)?;
                let mut preview = koru_ai_core::bots::BotReplyPreview::new(
                    koru_ai_core::MessageId::from_uuid(id(reply.clone())?),
                    &content.body,
                );
                if let Some(preview) = &mut preview {
                    if preview.markdown.len() > reply_bytes_left {
                        let mut end = reply_bytes_left;
                        while !preview.markdown.is_char_boundary(end) {
                            end -= 1;
                        }
                        preview.markdown.truncate(end);
                        preview.truncated = true;
                    }
                    reply_bytes_left -= preview.markdown.len();
                }
                let run = crate::routines::run_report(c, reply)?;
                card["routine"] = json!({"routine":routine,"occurrence":occurrence,"at_ms":at_ms,"manual":manual,"reply":reply,"preview":preview,"run":run});
            }
        } else if let Some(reference) = row.reference {
            let reference: Value = decode(&reference)?;
            card["workspace"] = reference.get("workspace").cloned().unwrap_or(Value::Null);
            card["document"] = reference.get("document").cloned().unwrap_or(Value::Null);
            card["title"] = reference.get("title").cloned().unwrap_or(json!(""));
        }
        items.push(card);
    }
    Ok(json!({"items":items,"next":if more {next}else{None}}))
}
