// SPDX-License-Identifier: MPL-2.0
//! Existing list cursors over bounded engine reads. Chat metadata is a view;
//! it is never copied into the ordinary AI database.
use super::*;
use koru_ai_core::{Chat, ProfileId, Timestamp};

#[derive(serde::Deserialize)]
struct Page<C> {
    items: Vec<person::Thread>,
    next: Option<C>,
}

fn cursor(thread: &person::Thread) -> BotChatCursor {
    BotChatCursor {
        main: thread.kind == "main",
        updated_at_ms: thread.updated_at_ms,
        chat_id: ChatId::from_uuid(thread.id),
    }
}

impl Gateway {
    pub(super) fn conversation_view(
        bot: &Bot,
        thread: &person::Thread,
        profile: ProfileId,
    ) -> Result<BotConversation, Error> {
        let settings = thread.settings.as_ref().ok_or(Error::NotAllowed)?;
        let label = BotChatLabel {
            bot_id: bot.id,
            bot_name: bot.config.name.clone(),
            purpose: if thread.kind == "main" {
                BotChatPurpose::Main
            } else {
                BotChatPurpose::Additional
            },
        };
        Ok(BotConversation {
            activity: None,
            label: label.clone(),
            chat: Chat {
                id: ChatId::from_uuid(thread.id),
                title: if thread.title.is_empty() {
                    koru_ai_core::NEW_CHAT_TITLE.into()
                } else {
                    thread.title.clone()
                },
                private: true,
                current_model: model_view(&settings.configuration)?,
                branched_from: if thread.kind == "branch" {
                    thread
                        .origin_thread
                        .zip(thread.origin_message)
                        .map(|(chat, message)| koru_ai_core::BranchOrigin {
                            chat_id: ChatId::from_uuid(chat),
                            through_message_id: koru_ai_core::MessageId::from_uuid(message),
                        })
                } else {
                    None
                },
                agent_working_folder: Some(bot.config.working_folder.clone()),
                agent_mode: settings
                    .configuration
                    .selection
                    .mode
                    .as_ref()
                    .map(|mode| mode.as_str().to_owned()),
                agent_fast: settings.configuration.selection.fast,
                pinned_at: None,
                profile_id: Some(profile),
                bot: Some(label),
                created_at: Timestamp::from_millis(thread.created_at_ms),
                updated_at: Timestamp::from_millis(thread.updated_at_ms),
            },
        })
    }

    pub(super) fn window_lists(
        &self,
        owner: BotOwner,
        command: BotCommand,
    ) -> Result<BotResponse, Error> {
        match command {
            BotCommand::ListBotChats {
                view,
                bot_id,
                cursor: after,
                limit,
            } => {
                let bot = self.bot_view(
                    owner,
                    self.person_read(
                        owner,
                        Query::Bot {
                            bot: bot_id.as_uuid(),
                        },
                    )?,
                )?;
                if let Some(view) = view {
                    if after.is_some() {
                        return Err(Error::InvalidRequest);
                    }
                    if view.workspace != bot.home_workspace && !view.include_global {
                        return Err(Error::NotAllowed);
                    }
                    return self.ranked_chats(owner, &bot, view, limit);
                }
                let profile = self.window_profile(owner, bot.home_workspace)?;
                let page: Page<person::ConversationCursor> = self.person_read(
                    owner,
                    Query::Conversations {
                        bot: bot_id.as_uuid(),
                        after: after.map(|c| person::ConversationCursor {
                            main: c.main,
                            updated_at_ms: c.updated_at_ms,
                            thread: c.chat_id.as_uuid(),
                        }),
                        limit,
                    },
                )?;
                let mut chats = vec![];
                let mut bytes = 0;
                let mut last = None;
                let mut more = page.next.is_some();
                for thread in page.items {
                    let item = Self::conversation_view(&bot, &thread, profile)?;
                    let size = serde_json::to_vec(&item)
                        .map_err(|_| Error::EngineUnavailable)?
                        .len();
                    if bytes + size > person::MAX_COMMAND_BYTES {
                        more = true;
                        break;
                    }
                    bytes += size;
                    last = Some(cursor(&thread));
                    chats.push(item);
                }
                if more && last.is_none() {
                    return Err(Error::InputTooSmall);
                }
                Ok(BotResponse::Chats {
                    page: BotChatPage {
                        view: None,
                        chats,
                        next_cursor: if more { last } else { None },
                    },
                })
            }
            BotCommand::ListBotArtifacts {
                bot_id,
                cursor,
                limit,
            } => {
                let page: person::ArtifactPage = self.person_read(
                    owner,
                    Query::Artifacts {
                        bot: bot_id.as_uuid(),
                        before: cursor.map(|c| person::ArtifactCursor {
                            saved_at_ms: c.saved_at_ms,
                            id: c.id,
                        }),
                        limit,
                    },
                )?;
                let artifacts = page
                    .items
                    .into_iter()
                    .filter_map(|item| {
                        let kind = match item.kind.as_str() {
                            "page" => koru_ai_core::bots::BotArtifactKind::Page,
                            "table" => koru_ai_core::bots::BotArtifactKind::Table,
                            "task" => koru_ai_core::bots::BotArtifactKind::Task,
                            _ => return None,
                        };
                        Some(koru_ai_core::bots::BotArtifact {
                            id: item.id,
                            kind,
                            document: item.document.map(koru_ai_core::DocumentId::from_uuid),
                            workspace: item.workspace.map(koru_ai_core::WorkspaceId::from_uuid),
                            title: item.title,
                            saved_at_ms: item.saved_at_ms,
                            routine: item.routine,
                        })
                    })
                    .collect();
                Ok(BotResponse::Artifacts {
                    page: koru_ai_core::bots::BotArtifactPage {
                        artifacts,
                        next_cursor: page.next.map(|c| koru_ai_core::bots::BotArtifactCursor {
                            saved_at_ms: c.saved_at_ms,
                            id: c.id,
                        }),
                    },
                })
            }
            BotCommand::ListTrashedBotChats {
                workspace,
                include_global,
                cursor: after,
                limit,
            } => {
                let (profile, proof) = self.window_scope(owner, workspace, include_global)?;
                let membership =
                    Self::membership(owner, proof.as_ref(), after.as_ref().map(|c| c.membership))?;
                let page: Page<Uuid> = self.scoped_read(
                    owner,
                    Query::TrashedConversations {
                        workspace: workspace.as_uuid(),
                        after: after.map(|cursor| cursor.chat_id.as_uuid()),
                        limit,
                    },
                    proof,
                )?;
                let mut bots = std::collections::BTreeMap::new();
                let mut chats = vec![];
                let mut rooms = vec![];
                let mut last = None;
                let mut bytes = 0;
                let mut more = page.next.is_some();
                for thread in page.items {
                    if thread.room.is_some() {
                        let room = Self::room_view(thread)?;
                        let size = serde_json::to_vec(&room)
                            .map_err(|_| Error::EngineUnavailable)?
                            .len();
                        if bytes + size > person::MAX_COMMAND_BYTES {
                            more = true;
                            break;
                        }
                        bytes += size;
                        last = Some(ChatId::from_uuid(room.thread));
                        rooms.push(room);
                        continue;
                    }
                    let key = thread.bot.ok_or(Error::StorageUnavailable)?;
                    if let std::collections::btree_map::Entry::Vacant(entry) = bots.entry(key) {
                        entry.insert(
                            self.bot_view(
                                owner,
                                self.person_read(owner, Query::Bot { bot: key })?,
                            )?,
                        );
                    }
                    let bot = &bots[&key];
                    let (request_id, kind, at) = if let Some(holder) = thread
                        .held_by
                        .as_ref()
                        .filter(|holder| holder.lifecycle == person::Lifecycle::Trashed)
                    {
                        (
                            BotRequestId::from_uuid(holder.request),
                            BotLifecycleKind::TrashChat,
                            holder.completed_at_ms,
                        )
                    } else {
                        let holder = bot.held_by.as_ref().ok_or(Error::StorageUnavailable)?;
                        (holder.request_id, holder.kind, holder.completed_at_ms)
                    };
                    let item = BotTrashedChat {
                        conversation: Self::conversation_view(bot, &thread, profile)?,
                        trashed_by: BotTrashedBy { request_id, kind },
                        trashed_at_ms: at,
                        restore: if bot.lifecycle == BotLifecycle::Active {
                            BotChatRestore::Conversation
                        } else {
                            BotChatRestore::Bot
                        },
                        bot_held_by: bot.held_by.clone(),
                    };
                    let size = serde_json::to_vec(&item)
                        .map_err(|_| Error::EngineUnavailable)?
                        .len();
                    if bytes + size > person::MAX_COMMAND_BYTES {
                        more = true;
                        break;
                    }
                    bytes += size;
                    last = Some(item.conversation.chat.id);
                    chats.push(item);
                }
                let next_cursor = if more {
                    last.map(|chat_id| BotTrashedChatCursor {
                        chat_id,
                        membership,
                    })
                } else {
                    None
                };
                if more && next_cursor.is_none() {
                    return Err(Error::InputTooSmall);
                }
                Ok(BotResponse::TrashedChats {
                    page: BotTrashedChatPage {
                        rooms,
                        chats,
                        next_cursor,
                    },
                })
            }
            BotCommand::ListActivity {
                workspace,
                cursor,
                include_global,
            } => {
                let (_, proof) = self.window_scope(owner, workspace, include_global)?;
                let membership =
                    Self::membership(owner, proof.as_ref(), cursor.as_ref().map(|c| c.membership))?;
                #[derive(serde::Deserialize)]
                struct Item {
                    bot: Option<Uuid>,
                    room_title: Option<String>,
                    thread: Uuid,
                    needs_you: bool,
                    #[serde(default)]
                    failed_start: bool,
                }
                #[derive(serde::Deserialize)]
                struct Activity {
                    items: Vec<Item>,
                    truncated: bool,
                    next: Option<BotActivityCursor>,
                }
                let activity: Activity = self.scoped_read(
                    owner,
                    Query::Activity {
                        workspace: workspace.as_uuid(),
                        after: cursor,
                    },
                    proof,
                )?;
                Ok(BotResponse::Activity {
                    activity: BotActivityPage {
                        rooms: activity
                            .items
                            .iter()
                            .filter_map(|i| {
                                Some(RoomActivity {
                                    thread: ChatId::from_uuid(i.thread),
                                    title: i.room_title.clone()?,
                                })
                            })
                            .collect(),
                        next_cursor: activity.next.map(|cursor| BotActivityCursor {
                            membership,
                            ..cursor
                        }),
                        truncated: activity.truncated,
                        entries: activity
                            .items
                            .into_iter()
                            .filter_map(|item| {
                                Some(BotActivity {
                                    bot_id: BotId::from_uuid(item.bot?),
                                    chat_id: ChatId::from_uuid(item.thread),
                                    state: if item.needs_you {
                                        BotActivityState::NeedsYou
                                    } else if item.failed_start {
                                        BotActivityState::CouldNotStart
                                    } else {
                                        BotActivityState::Running
                                    },
                                })
                            })
                            .collect(),
                    },
                })
            }
            _ => Err(Error::EngineUnavailable),
        }
    }
}
