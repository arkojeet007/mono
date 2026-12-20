// SPDX-License-Identifier: MPL-2.0
//! Settings and pause controls reuse the same authority and receipt path as
//! engine person commands. No legacy database or derived mutation cache.
use super::*;

impl Gateway {
    pub(super) fn update_action(
        &self,
        owner: BotOwner,
        bot_id: BotId,
        expected_revision: u64,
        config: BotConfig,
    ) -> Result<Change, Error> {
        let current: person::Bot = self.person_read(
            owner,
            Query::Bot {
                bot: bot_id.as_uuid(),
            },
        )?;
        if config.role.workspace != current.definition.access.workspace {
            return Err(Error::InvalidRequest);
        }
        let managed = koru_bots_engine::folders::managed_path(&self.root, bot_id.as_uuid());
        let folder = if std::path::Path::new(&config.working_folder) == managed {
            None
        } else {
            Some(config.working_folder.clone())
        };
        let creation = BotCreationConfig {
            name: config.name,
            avatar: config.avatar,
            model: config.model,
            mode: config.mode,
            fast: config.fast,
        };
        let mut configuration = configured(&creation, folder)?;
        // The settings form only contains user choices. A rename must keep
        // the engine's session boundaries after a folder or agent change.
        let saved = &current.definition.configuration;
        if configuration.provider == saved.provider
            && configuration.selection == saved.selection
            && configuration.working_folder == saved.working_folder
        {
            configuration = saved.clone();
        }
        Ok(Change::Configure {
            bot: bot_id.as_uuid(),
            revision: expected_revision,
            name: creation.name,
            avatar: creation.avatar,
            configuration,
            role: Some(config.role.document.as_uuid()),
        })
    }
    /// **Move a Bot to `folder`** (2026-12-01), off the engine's actor:
    ///
    /// 1. `folder` must be a folder that exists, not one of Koru's own, and
    ///    not the Bot's folder itself. One inside the Bot's folder, or one
    ///    holding it, is switched to without moving the person's files: only
    ///    the handoff notes follow (2026-12-02).
    /// 2. If it already holds any name of the Bot's, nothing moves and the
    ///    clashing names are the answer.
    /// 3. Every entry of the Bot's folder moves into it, all or none.
    /// 4. The engine records the folder only while the Bot is not working
    ///    (`bot_working` otherwise); if it refuses, the files go back.
    /// 5. The folder Koru kept for the Bot is removed once empty; a folder
    ///    the person chose stays.
    ///
    /// A request asked again after it was made finds nothing left to move
    /// and the engine's receipt answers it.
    fn move_folder(
        &self,
        owner: BotOwner,
        request_id: BotRequestId,
        bot_id: BotId,
        expected_revision: u64,
        folder: &str,
    ) -> Result<BotResponse, Error> {
        use koru_bots_engine::folders::{self, relocate};
        let current: person::Bot = self.person_read(
            owner,
            Query::Bot {
                bot: bot_id.as_uuid(),
            },
        )?;
        let managed = folders::managed_path(&self.root, bot_id.as_uuid());
        let chosen = current.definition.configuration.working_folder.clone();
        let from = chosen
            .as_deref()
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| managed.clone());
        let to = folders::selected(
            self.folders.as_ref(),
            std::path::Path::new(folder),
            std::slice::from_ref(&self.root),
        )
        .map_err(|error| match error {
            folders::Failure::Unavailable => Error::StorageUnavailable,
            folders::Failure::Reserved => Error::NotAllowed,
            _ => Error::InvalidRequest,
        })?;
        if to == from {
            return Err(Error::InvalidRequest);
        }
        let target = to.to_str().ok_or(Error::InvalidRequest)?.to_owned();
        // **One folder holds the other** (Steven, 2026-12-02: "Is not
        // letting me switch the folder to the parent folder"): the Bot
        // switches without moving the person's files — in the parent they
        // are already where it will work, from a subfolder the rest stays
        // out of its view on purpose. Only its handoff notes follow.
        if to.starts_with(&from) || from.starts_with(&to) {
            let handoffs = relocate::move_handoffs(&from, &to).unwrap_or_else(|error| {
                tracing::warn!(target: "koru::bots", event = "folder.handoffs_not_moved", %error);
                false
            });
            let action = Change::MoveFolder {
                bot: bot_id.as_uuid(),
                revision: expected_revision,
                folder: Some(target),
            };
            return match self.window_change::<person::Bot>(owner, request_id, action) {
                Ok(bot) => {
                    tracing::info!(target: "koru::bots", event = "folder.switched", bot = %bot_id.as_uuid(), handoffs);
                    Ok(BotResponse::Bot {
                        bot: self.bot_view(owner, bot)?,
                    })
                }
                Err(error) => {
                    if handoffs && let Err(undo) = relocate::move_handoffs_back(&from, &to) {
                        tracing::error!(target: "koru::bots", event = "folder.move_back_failed", %undo);
                    }
                    Err(error)
                }
            };
        }
        let present = from.is_dir();
        if present {
            let clashes = relocate::clashes(&from, &to).map_err(|_| Error::StorageUnavailable)?;
            if !clashes.is_empty() {
                let more = clashes.len().saturating_sub(MAX_FOLDER_CLASHES) as u32;
                return Ok(BotResponse::FolderNotMoved {
                    in_use: Vec::new(),
                    clashes: clashes.into_iter().take(MAX_FOLDER_CLASHES).collect(),
                    more,
                });
            }
        }
        let moved = if present {
            match relocate::move_all(&from, &to) {
                Ok(moved) => moved,
                // **Held open by a program**: named, so it can be closed.
                Err(refused) if refused.in_use() => {
                    tracing::warn!(target: "koru::bots", event = "folder.move_in_use", %refused);
                    return Ok(BotResponse::FolderNotMoved {
                        clashes: Vec::new(),
                        more: 0,
                        in_use: vec![refused.entry.to_string_lossy().into_owned()],
                    });
                }
                Err(refused) => {
                    tracing::warn!(target: "koru::bots", event = "folder.move_failed", %refused);
                    return Err(Error::StorageUnavailable);
                }
            }
        } else {
            Vec::new()
        };
        let action = Change::MoveFolder {
            bot: bot_id.as_uuid(),
            revision: expected_revision,
            folder: Some(target),
        };
        match self.window_change::<person::Bot>(owner, request_id, action) {
            Ok(bot) => {
                if chosen.is_none() && present {
                    let _ = relocate::remove_if_empty(&from);
                }
                tracing::info!(target: "koru::bots", event = "folder.moved", bot = %bot_id.as_uuid(), entries = moved.len());
                Ok(BotResponse::Bot {
                    bot: self.bot_view(owner, bot)?,
                })
            }
            Err(error) => {
                if let Err(undo) = relocate::move_back(&moved, &from, &to) {
                    tracing::error!(target: "koru::bots", event = "folder.move_back_failed", %undo);
                }
                Err(error)
            }
        }
    }
    fn control_response(
        bot_id: BotId,
        request_id: BotRequestId,
        kind: person::ControlKind,
    ) -> BotResponse {
        BotResponse::Operation {
            operation: BotOperation {
                bot_id,
                request_id,
                run_id: None,
                status: BotOperationStatus::Accepted,
                kind: match kind {
                    person::ControlKind::Pause => BotOperationKind::Pause,
                    person::ControlKind::Resume => BotOperationKind::Resume,
                    person::ControlKind::Access => BotOperationKind::UpdateAccess,
                },
            },
        }
    }
    pub(super) fn window_change<T: serde::de::DeserializeOwned>(
        &self,
        owner: BotOwner,
        id: BotRequestId,
        action: Change,
    ) -> Result<T, Error> {
        let reply = self.execute_owner(
            owner,
            Command::Change {
                id: id.as_uuid(),
                action,
            },
        )?;
        let receipt: koru_bots_engine::messages::Receipt<T> =
            serde_json::from_value(reply).map_err(|_| Error::EngineUnavailable)?;
        Ok(receipt.answer)
    }

    fn library_view(bot: person::Bot) -> Result<BotLibraryView, Error> {
        let home = bot.definition.access.workspace;
        let page = |id| BotPage {
            workspace: home,
            document: DocumentId::from_uuid(id),
        };
        Ok(BotLibraryView {
            bot_id: BotId::from_uuid(bot.id),
            revision: bot.revision,
            role: page(bot.definition.role.ok_or(Error::InvalidRequest)?),
            knowledge: bot.definition.knowledge.into_iter().map(page).collect(),
            memory: bot.definition.memory.map(page),
        })
    }

    fn team_view(owner: BotOwner, team: person::Team) -> BotResponse {
        BotResponse::TeamPause {
            team: TeamPauseView {
                owner_device: owner.device,
                paused: team.paused,
                revision: team.revision,
                stage: TeamPauseStage::Acknowledged,
                pending_since_ms: None,
            },
        }
    }

    pub(super) fn window_management(
        &self,
        owner: BotOwner,
        command: BotCommand,
    ) -> Result<BotResponse, Error> {
        match command {
            BotCommand::ReadOperation { request_id, bot_id }
            | BotCommand::ReconcileOperation { request_id, bot_id } => {
                let receipt: person::ControlReceipt = self.person_read(
                    owner,
                    Query::ControlReceipt {
                        bot: bot_id.as_uuid(),
                        request: request_id.as_uuid(),
                    },
                )?;
                Ok(Self::control_response(bot_id, request_id, receipt.kind))
            }
            BotCommand::SetScope {
                request_id,
                bot_id,
                workspace,
                profile,
                expected_revision,
                scope,
            } => {
                let _: serde_json::Value = self.window_change(
                    owner,
                    request_id,
                    Change::SetScope {
                        bot: bot_id.as_uuid(),
                        workspace: workspace.as_uuid(),
                        profile: profile.as_uuid(),
                        revision: expected_revision,
                        scope,
                    },
                )?;
                // A replay returns today's listed Bot, never an old permission
                // snapshot stored in a durable receipt.
                let bot = self.person_read(
                    owner,
                    Query::Bot {
                        bot: bot_id.as_uuid(),
                    },
                )?;
                Ok(BotResponse::Bot {
                    bot: self.bot_view(owner, bot)?,
                })
            }
            BotCommand::UpdateAccess {
                request_id,
                bot_id,
                expected_revision,
                expected_policy_revision,
                access,
                selected_pages,
                connections,
                may_ask,
            } => {
                let bot: person::Bot = self.person_read(
                    owner,
                    Query::Bot {
                        bot: bot_id.as_uuid(),
                    },
                )?;
                let mut normalized = selected_pages.clone();
                normalize_pages(&mut normalized, bot.definition.access.workspace)
                    .map_err(authority_error)?;
                let _: person::Bot = self.window_change(
                    owner,
                    request_id,
                    Change::Permissions {
                        bot: bot_id.as_uuid(),
                        revision: expected_revision,
                        policy_revision: expected_policy_revision,
                        access: match access {
                            BotAccess::Default => koru_delegate_core::BotAccess::Default,
                            BotAccess::Workspace => koru_delegate_core::BotAccess::Workspace,
                        },
                        selected_pages: selected_pages
                            .into_iter()
                            .map(|page| page.document.as_uuid())
                            .collect(),
                        connections,
                        may_ask,
                    },
                )?;
                Ok(Self::control_response(
                    bot_id,
                    request_id,
                    person::ControlKind::Access,
                ))
            }
            BotCommand::CreateChat { request_id, bot_id } => {
                let thread: person::Thread = self.window_change(
                    owner,
                    request_id,
                    Change::Conversation {
                        bot: bot_id.as_uuid(),
                        title: String::new(),
                    },
                )?;
                Ok(BotResponse::Chat {
                    reference: BotChatReference {
                        bot_id,
                        chat_id: ChatId::from_uuid(thread.id),
                    },
                })
            }
            BotCommand::Update {
                request_id,
                bot_id,
                expected_revision,
                config,
            } => {
                let action = self.update_action(owner, bot_id, expected_revision, config)?;
                let bot = self.window_change(owner, request_id, action)?;
                Ok(BotResponse::Bot {
                    bot: self.bot_view(owner, bot)?,
                })
            }
            BotCommand::MoveFolder {
                request_id,
                bot_id,
                expected_revision,
                folder,
            } => self.move_folder(owner, request_id, bot_id, expected_revision, &folder),
            BotCommand::ReadLibrary { bot_id } => {
                let bot = self.person_read(
                    owner,
                    Query::Bot {
                        bot: bot_id.as_uuid(),
                    },
                )?;
                Ok(BotResponse::Library {
                    library: Self::library_view(bot)?,
                })
            }
            BotCommand::SetKnowledge {
                request_id,
                bot_id,
                expected_revision,
                pages,
            } => {
                let current: person::Bot = self.person_read(
                    owner,
                    Query::Bot {
                        bot: bot_id.as_uuid(),
                    },
                )?;
                validate_knowledge(&pages, current.definition.access.workspace)
                    .map_err(authority_error)?;
                let bot: person::Bot = self.window_change(
                    owner,
                    request_id,
                    Change::Knowledge {
                        bot: bot_id.as_uuid(),
                        revision: expected_revision,
                        knowledge: pages.iter().map(|page| page.document.as_uuid()).collect(),
                    },
                )?;
                Ok(BotResponse::KnowledgeSaved {
                    receipt: BotKnowledgeReceipt {
                        bot_id,
                        request_id,
                        revision: bot.revision,
                        pages: Self::library_view(bot)?.knowledge,
                    },
                })
            }
            BotCommand::SetMemory {
                request_id,
                bot_id,
                expected_revision,
                memory,
            } => {
                let current: person::Bot = self.person_read(
                    owner,
                    Query::Bot {
                        bot: bot_id.as_uuid(),
                    },
                )?;
                if memory
                    .as_ref()
                    .is_some_and(|page| page.workspace != current.definition.access.workspace)
                {
                    return Err(Error::InvalidRequest);
                }
                let bot = self.window_change(
                    owner,
                    request_id,
                    Change::Memory {
                        bot: bot_id.as_uuid(),
                        revision: expected_revision,
                        memory: memory.map(|page| page.document.as_uuid()),
                    },
                )?;
                Ok(BotResponse::Bot {
                    bot: self.bot_view(owner, bot)?,
                })
            }
            BotCommand::Pause {
                request_id,
                bot_id,
                expected_revision,
            }
            | BotCommand::Resume {
                request_id,
                bot_id,
                expected_revision,
            } => {
                let paused = matches!(command, BotCommand::Pause { .. });
                let _: person::Bot = self.window_change(
                    owner,
                    request_id,
                    Change::Pause {
                        bot: bot_id.as_uuid(),
                        revision: expected_revision,
                        paused,
                    },
                )?;
                Ok(Self::control_response(
                    bot_id,
                    request_id,
                    if paused {
                        person::ControlKind::Pause
                    } else {
                        person::ControlKind::Resume
                    },
                ))
            }
            BotCommand::PauseTeam {
                request_id,
                expected_team_revision,
            }
            | BotCommand::ResumeTeam {
                request_id,
                expected_team_revision,
            } => {
                let paused = matches!(command, BotCommand::PauseTeam { .. });
                Ok(Self::team_view(
                    owner,
                    self.window_change(
                        owner,
                        request_id,
                        Change::Team {
                            revision: expected_team_revision,
                            paused,
                        },
                    )?,
                ))
            }
            BotCommand::ReadTeamPause {} => Ok(Self::team_view(
                owner,
                self.person_read(owner, Query::Team)?,
            )),
            // Remaining controls are composed in subsequent P1.7 increments.
            command => self.window_lifecycle(owner, command),
        }
    }
}
