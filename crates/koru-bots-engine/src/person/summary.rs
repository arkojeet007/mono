// SPDX-License-Identifier: MPL-2.0
//! Batched owner-list facts. Only indexed published main words can be a preview.
use super::*;
use crate::membership::bot_workspace;
use koru_ai_core::bots::{BotMainPreview, BotSummary};
use rusqlite::{Connection, params};
use std::collections::HashMap;

pub(super) fn page(
    c: &Connection,
    who: &Person,
    workspace: &str,
    keys: &[String],
) -> Result<HashMap<Uuid, BotSummary>, Error> {
    let sql = format!(
        "{} SELECT b.id,m.id,m.accepted_at_ms,
        substr(json_extract(CAST(m.payload AS TEXT),'$.body'),1,512),
        (SELECT count(*) FROM routine_occurrences o JOIN routines r ON r.id=o.routine
         WHERE r.bot=b.id AND o.review='pending'),
        (SELECT count(*) FROM eligible e WHERE e.bot=b.id AND e.needs_you),
        (SELECT count(*) FROM eligible e WHERE e.bot=b.id AND e.failed_start),
        (SELECT COALESCE(MAX(COALESCE((SELECT msg.accepted_at_ms FROM messages msg
            WHERE msg.thread=t.id AND msg.kind='words' AND msg.state IN ('accepted','published')
            ORDER BY msg.sequence DESC LIMIT 1),t.created_at_ms)),0)
          FROM threads t WHERE t.bot=b.id AND t.lifecycle<>'trashed'
          AND {} AND NOT EXISTS(SELECT 1 FROM room_floor rf WHERE rf.thread=t.id)), b.scope,
        (SELECT b.role_page FROM creations c WHERE c.bot=b.id AND c.owner=b.owner AND c.terminal=1
         AND json_extract(CAST(c.record AS TEXT),'$.phase')='completed'
         AND json_extract(CAST(c.record AS TEXT),'$.seed.candidate')=b.role_page)
        FROM bots b JOIN threads main ON main.bot=b.id AND main.kind='main'
        LEFT JOIN messages m ON m.id=(SELECT id FROM messages
          WHERE thread=main.id AND sender=b.id AND kind='words' AND state='published'
          ORDER BY sequence DESC LIMIT 1)
        WHERE b.owner=?1 AND {}
          AND b.id IN (SELECT value FROM json_each(?4))",
        lists::ELIGIBLE,
        bot_workspace!(assignment "t.id"),
        bot_workspace!(listed "b.access", "b.scope")
    );
    c.prepare(&sql)?
        .query_map(
            params![
                who.owner,
                workspace,
                who.sender,
                serde_json::to_string(keys).map_err(|_| Error::InvalidRequest)?
            ],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, Option<i64>>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, u64>(4)?,
                    r.get::<_, u64>(5)?,
                    r.get::<_, u64>(6)?,
                    r.get::<_, i64>(7)?,
                    r.get::<_, String>(8)?,
                    r.get::<_, Option<String>>(9)?,
                ))
            },
        )?
        .map(|row| {
            let (
                bot,
                message,
                at,
                text,
                pending_results,
                open_requests,
                failed_starts,
                active_at_ms,
                scope,
                generated_instructions,
            ) = row?;
            Ok((
                id(bot)?,
                BotSummary {
                    generated_instructions: generated_instructions
                        .map(id)
                        .transpose()?
                        .map(koru_ai_core::DocumentId::from_uuid),
                    scope: match scope.as_str() {
                        "workspace" => koru_ai_core::bots::BotScope::Workspace,
                        "profile" => koru_ai_core::bots::BotScope::Profile,
                        _ => return Err(Error::SchemaTooNew),
                    },
                    latest: match (message, at, text) {
                        (Some(message), Some(at_ms), Some(text)) => Some(BotMainPreview {
                            message: koru_ai_core::MessageId::from_uuid(id(message)?),
                            at_ms,
                            text,
                        }),
                        _ => None,
                    },
                    pending_results,
                    open_requests,
                    failed_starts,
                    active_at_ms,
                },
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests;
