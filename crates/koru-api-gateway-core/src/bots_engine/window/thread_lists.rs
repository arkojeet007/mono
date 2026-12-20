// SPDX-License-Identifier: MPL-2.0
//! The engine ranks before cutting a page. Store labels and the window's
//! Chat projection can make it larger, so cut again using the same key.
use super::*;
use koru_ai_core::bots::threads as listing;
use std::collections::{BTreeMap, BTreeSet};

struct Names(BTreeMap<(WorkspaceId, DocumentId), String>);

impl Names {
    fn apply(&self, row: &mut listing::Row) {
        row.page_name = row
            .origin
            .as_ref()
            .and_then(|o| {
                Some((
                    WorkspaceId::from_uuid(o.workspace_id),
                    DocumentId::from_uuid(o.document_id?),
                ))
            })
            .and_then(|key| self.0.get(&key).cloned());
    }
}

fn fits<T: serde::Serialize>(item: &T, bytes: &mut usize) -> Result<bool, Error> {
    *bytes += serde_json::to_vec(item)
        .map_err(|_| Error::EngineUnavailable)?
        .len()
        + 1;
    Ok(*bytes <= person::MAX_COMMAND_BYTES)
}

// Includes both page wrappers, exact counts, stamp and largest cursor.
const ENVELOPE: usize = 1024;

impl Gateway {
    fn names<'a>(
        &self,
        owner: BotOwner,
        workspace: WorkspaceId,
        proof: Option<&person::ProfileWorkspaces>,
        rows: impl Iterator<Item = &'a listing::Row>,
    ) -> Result<Names, Error> {
        let mut batches = BTreeMap::<WorkspaceId, BTreeSet<DocumentId>>::new();
        for origin in rows.filter_map(|row| row.origin.as_ref()) {
            let Some(document) = origin.document_id else {
                continue;
            };
            if origin.workspace_id != workspace.as_uuid()
                && !proof.is_some_and(|p| p.homes.contains(&origin.workspace_id))
            {
                return Err(Error::NotAllowed);
            }
            batches
                .entry(WorkspaceId::from_uuid(origin.workspace_id))
                .or_default()
                .insert(DocumentId::from_uuid(document));
        }
        let mut names = BTreeMap::new();
        for (source, ids) in batches {
            if let Some(proof) = proof
                && self.window_profile(owner, source)?.as_uuid() != proof.profile
            {
                return Err(Error::NotAllowed);
            }
            let ids = ids.into_iter().collect::<Vec<_>>();
            for (document, name) in self
                .authority
                .page_names(owner, source, &ids)
                .map_err(authority_error)?
            {
                names.insert((source, document), name);
            }
        }
        Ok(Names(names))
    }

    pub(super) fn ranked_chats(
        &self,
        owner: BotOwner,
        bot: &Bot,
        view: listing::View,
        limit: u16,
    ) -> Result<BotResponse, Error> {
        let workspace = view.workspace;
        let (profile, proof) = self.window_scope(owner, workspace, view.include_global)?;
        if proof
            .as_ref()
            .is_some_and(|p| !p.homes.contains(&bot.home_workspace.as_uuid()))
        {
            return Err(Error::NotAllowed);
        }
        let person::RankedConversations { items, mut view } = self.scoped_read(
            owner,
            Query::RankedConversations {
                bot: bot.id.as_uuid(),
                view,
                limit,
            },
            proof.clone(),
        )?;
        let names = self.names(
            owner,
            workspace,
            proof.as_ref(),
            items.iter().map(|(_, row)| row),
        )?;
        let mut chats = Vec::<BotConversation>::new();
        let mut bytes = ENVELOPE;
        for (thread, mut activity) in items {
            names.apply(&mut activity);
            let mut item = Self::conversation_view(bot, &thread, profile)?;
            item.activity = Some(activity);
            if !fits(&item, &mut bytes)? {
                let after = chats
                    .last()
                    .and_then(|c| c.activity.as_ref())
                    .ok_or(Error::InputTooSmall)?
                    .rank();
                view.next = Some(listing::RankCursor {
                    stamp: view.stamp,
                    after,
                    selection: view.selection,
                });
                break;
            }
            chats.push(item);
        }
        Ok(BotResponse::Chats {
            page: BotChatPage {
                chats,
                next_cursor: None,
                view: Some(view),
            },
        })
    }

    pub(super) fn workspace_threads(
        &self,
        owner: BotOwner,
        request: listing::Threads,
    ) -> Result<listing::Page, Error> {
        let workspace = request.workspace;
        let (_, proof) = self.window_scope(owner, workspace, request.include_global)?;
        let mut page: listing::Page =
            self.scoped_read(owner, Query::WorkspaceThreads(request), proof.clone())?;
        let names = self.names(owner, workspace, proof.as_ref(), page.items.iter())?;
        let mut bytes = ENVELOPE;
        for mut row in std::mem::take(&mut page.items) {
            names.apply(&mut row);
            if !fits(&row, &mut bytes)? {
                let last = page.items.last().ok_or(Error::InputTooSmall)?;
                page.next = Some(listing::Cursor {
                    stamp: page.stamp,
                    activity_ms: last.activity_ms,
                    thread: last.thread,
                    selection: page.selection,
                });
                break;
            }
            page.items.push(row);
        }
        Ok(page)
    }
}
