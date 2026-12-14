// SPDX-License-Identifier: MPL-2.0
//! Existing lifecycle forms project the engine's exact reversal identities.
use super::*;

impl Gateway {
    pub(super) fn holder_view(
        holder: person::LifecycleHolder,
    ) -> Result<BotLifecycleHolder, Error> {
        Ok(BotLifecycleHolder {
            request_id: BotRequestId::from_uuid(holder.request),
            kind: match holder.lifecycle {
                person::Lifecycle::Archived => BotLifecycleKind::Archive,
                person::Lifecycle::Trashed => BotLifecycleKind::Trash,
                _ => return Err(Error::StorageUnavailable),
            },
            completed_at_ms: holder.completed_at_ms,
        })
    }

    fn lifecycle_view(operation: person::LifecycleOperation) -> Result<BotResponse, Error> {
        let kind = match (
            operation.source.is_some(),
            operation.thread.is_some(),
            operation.lifecycle,
        ) {
            (true, false, _) => BotLifecycleKind::Restore,
            (true, true, _) => BotLifecycleKind::RestoreChat,
            (false, false, person::Lifecycle::Archived) => BotLifecycleKind::Archive,
            (false, false, person::Lifecycle::Trashed) => BotLifecycleKind::Trash,
            (false, true, person::Lifecycle::Trashed) => BotLifecycleKind::TrashChat,
            _ => return Err(Error::InvalidRequest),
        };
        let chat_id = operation.thread.map(ChatId::from_uuid);
        Ok(BotResponse::Lifecycle {
            operation: BotLifecycleProgress {
                request_id: BotRequestId::from_uuid(operation.request),
                bot_id: BotId::from_uuid(operation.bot),
                kind,
                chat_id,
                source_request_id: operation.source.map(BotRequestId::from_uuid),
                stage: if operation.reversed_by.is_some() {
                    BotLifecycleStage::Reversed
                } else {
                    BotLifecycleStage::Completed
                },
                refusal: None,
                members: vec![BotLifecycleMemberOutcome {
                    subject: chat_id
                        .map(|chat_id| BotLifecycleSubject::Chat { chat_id })
                        .unwrap_or(BotLifecycleSubject::Bot),
                    intended: if operation.source.is_some() {
                        BotLifecycleIntended::Restore
                    } else {
                        BotLifecycleIntended::Hide
                    },
                    stage: BotLifecycleMemberStage::Acknowledged,
                    retained: None,
                }],
                left_in_place: BotLeftInPlace::of(kind),
                routines_needing_access: vec![],
                routines_still_on: vec![],
            },
        })
    }

    pub(super) fn window_lifecycle(
        &self,
        owner: BotOwner,
        command: BotCommand,
    ) -> Result<BotResponse, Error> {
        let (bot_id, request_id) = match command {
            BotCommand::Archive {
                request_id,
                bot_id,
                expected_revision,
            }
            | BotCommand::Trash {
                request_id,
                bot_id,
                expected_revision,
            }
            | BotCommand::Restore {
                request_id,
                bot_id,
                expected_revision,
                ..
            } => {
                let (lifecycle, source) = match command {
                    BotCommand::Archive { .. } => (person::Lifecycle::Archived, None),
                    BotCommand::Trash { .. } => (person::Lifecycle::Trashed, None),
                    BotCommand::Restore {
                        source_request_id, ..
                    } => (person::Lifecycle::Active, Some(source_request_id.as_uuid())),
                    _ => unreachable!(),
                };
                let _: person::Bot = self.window_change(
                    owner,
                    request_id,
                    Change::BotLifecycle {
                        bot: bot_id.as_uuid(),
                        revision: expected_revision,
                        lifecycle,
                        source,
                    },
                )?;
                (bot_id, request_id)
            }
            BotCommand::TrashChat {
                request_id,
                bot_id,
                chat_id,
                expected_revision,
            }
            | BotCommand::RestoreChat {
                request_id,
                bot_id,
                chat_id,
                expected_revision,
                ..
            } => {
                let (lifecycle, source) = match command {
                    BotCommand::RestoreChat {
                        source_request_id, ..
                    } => (person::Lifecycle::Active, Some(source_request_id.as_uuid())),
                    _ => (person::Lifecycle::Trashed, None),
                };
                let _: person::Thread = self.window_change(
                    owner,
                    request_id,
                    Change::ConversationLifecycle {
                        bot: bot_id.as_uuid(),
                        revision: expected_revision,
                        thread: chat_id.as_uuid(),
                        lifecycle,
                        source,
                    },
                )?;
                (bot_id, request_id)
            }
            BotCommand::DeleteBotForever {
                request_id,
                bot_id,
                deleted_by,
            } => {
                return self.delete_forever(owner, request_id, bot_id, None, deleted_by);
            }
            BotCommand::DeleteChatForever {
                request_id,
                bot_id,
                chat_id,
            } => return self.delete_forever(owner, request_id, bot_id, Some(chat_id), None),
            BotCommand::ReadLifecycleOperation { request_id, bot_id } => (bot_id, request_id),
            command => return self.window_lists(owner, command),
        };
        Self::lifecycle_view(self.person_read(
            owner,
            Query::LifecycleOperation {
                bot: bot_id.as_uuid(),
                request: request_id.as_uuid(),
            },
        )?)
    }

    /// **Delete forever** (Steven, 2026-11-24). The engine removes its rows
    /// in one transaction; then the Bot's Role and Memory pages go to the
    /// workspace's Trash, and its own folders are removed: the Bot's
    /// `<root>/bots/<id>` and each removed conversation's attachments. A
    /// folder the person chose for it is never touched. A worker still
    /// closing may hold a file open a moment, so the folders are retried
    /// for a while off this thread.
    fn delete_forever(
        &self,
        owner: BotOwner,
        request_id: BotRequestId,
        bot_id: BotId,
        chat_id: Option<ChatId>,
        deleted_by: Option<String>,
    ) -> Result<BotResponse, Error> {
        // A label, not an identity; bounded as the schema says.
        let deleted_by = deleted_by.filter(|by| !by.trim().is_empty() && by.chars().count() <= 256);
        let id = request_id.as_uuid();
        let bot = bot_id.as_uuid();
        let command = match chat_id {
            None => Command::PurgeBot { id, bot },
            Some(chat) => Command::PurgeThread {
                id,
                bot: Some(bot),
                thread: chat.as_uuid(),
                room: None,
            },
        };
        let result: koru_bots_engine::messages::Receipt<person::Purged> =
            serde_json::from_value(self.execute_owner(owner, command)?)
                .map_err(|_| Error::EngineUnavailable)?;
        let purged = result.answer;
        if let Some(workspace) = purged.workspace {
            for page in &purged.pages {
                // Already in Trash, or deleted by the person: nothing to do.
                let _ = self.authority.trash_page(
                    &BotPage {
                        workspace: WorkspaceId::from_uuid(workspace),
                        document: DocumentId::from_uuid(*page),
                    },
                    deleted_by.as_deref(),
                );
            }
        }
        self.remove_purged_folders(&purged)?;
        Ok(BotResponse::DeletedForever {
            bot_id,
            chat_id,
            replayed: result.replayed,
        })
    }

    pub(super) fn remove_purged_folders(&self, purged: &person::Purged) -> Result<(), Error> {
        let bots = self.root.join("bots");
        let mut folders: Vec<std::path::PathBuf> = purged
            .threads
            .iter()
            .map(|thread| bots.join("attachments").join(thread.to_string()))
            .collect();
        if purged.whole {
            folders.push(bots.join(purged.bot.ok_or(Error::StorageUnavailable)?.to_string()));
        }
        remove_folders(self.files.clone(), folders);
        Ok(())
    }
}

/// Remove each folder and what is in it, retrying for up to ten seconds
/// while a closing worker still holds a file. `remove_dir_all` removes a
/// link inside it, never what the link points to.
fn remove_folders(
    files: std::sync::Arc<dyn crate::bots_engine::attachments::files::Files>,
    mut folders: Vec<std::path::PathBuf>,
) {
    let mut sweep = move || {
        folders.retain(|folder| match files.remove_tree(folder) {
            Ok(()) => false,
            Err(error) => error.kind() != std::io::ErrorKind::NotFound,
        });
        folders.is_empty()
    };
    if sweep() {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("bot-delete-folders".into())
        .spawn(move || {
            for _ in 0..20 {
                std::thread::sleep(std::time::Duration::from_millis(500));
                if sweep() {
                    return;
                }
            }
            tracing::warn!(target: "koru_bots::delete", "a deleted Bot's folder is still in use and was left");
        });
}
