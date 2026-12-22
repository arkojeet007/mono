// SPDX-License-Identifier: MPL-2.0
//! Typed shared-chat projection over the same person commands and receipts.
use super::*;
use koru_ai_wire::bot_threads as wire;
use koru_bots_engine::messages::{self, Receipt};
use readiness::Refusal;

fn convert<T: serde::de::DeserializeOwned>(value: impl serde::Serialize) -> Result<T, Error> {
    serde_json::from_value(serde_json::to_value(value).map_err(|_| Error::EngineUnavailable)?)
        .map_err(|_| Error::EngineUnavailable)
}

impl Gateway {
    pub(super) fn room_view(thread: person::Thread) -> Result<wire::RoomThread, Error> {
        Ok(wire::RoomThread {
            thread: thread.id,
            bot: thread.bot,
            settings_revision: thread.settings.map(|s| s.revision),
            title: thread.title,
            revision: thread.revision,
            updated_at_ms: thread.updated_at_ms,
            lifecycle: match thread.lifecycle {
                person::Lifecycle::Active => "active",
                person::Lifecycle::Archived => "archived",
                person::Lifecycle::Trashed => "trashed",
            }
            .into(),
            held_by: thread.held_by.map(|h| h.request),
            room: thread.room.ok_or(Error::NotAllowed)?,
        })
    }

    pub(in crate::bots_engine) fn thread_command(
        &self,
        principal: &GatewayPrincipal,
        command: wire::Command,
        validate: impl Fn(&Configuration) -> Result<(), koru_ai_wire::Failure>,
    ) -> Result<wire::Response, Refusal> {
        if !permitted(principal) {
            return Err(Error::NotAllowed.into());
        }
        let owner = self.authority.owner().map_err(authority_error)?;
        let read = |query| self.execute_owner(owner, Command::Read { query });
        let execute = |command| self.validated_execute(principal, command, &validate);
        let room_change =
            |id, thread: ChatId, revision, lifecycle, source| -> Result<wire::Response, Refusal> {
                let current: person::ThreadView = convert(read(Query::Thread {
                    thread: thread.as_uuid(),
                })?)?;
                let room = current.thread.room.ok_or(Error::NotAllowed)?;
                self.window_workspace(owner, WorkspaceId::from_uuid(room.workspace_id))?;
                let receipt: Receipt<person::Thread> = convert(execute(Command::Change {
                    id,
                    action: Change::ThreadLifecycle {
                        thread: thread.as_uuid(),
                        revision,
                        lifecycle,
                        source,
                    },
                })?)?;
                Ok(wire::Response::RoomChanged {
                    request: id,
                    room: Self::room_view(receipt.answer)?,
                    replayed: receipt.replayed,
                })
            };
        Ok(match command {
            wire::Command::CreateRoom {
                id,
                workspace,
                title,
                bots,
                lead,
            } => {
                let lead = lead
                    .or_else(|| bots.first().copied())
                    .ok_or(Error::InvalidRequest)?;
                let receipt: Receipt<person::Thread> = convert(execute(Command::Change {
                    id,
                    action: Change::CreateRoom {
                        workspace,
                        title,
                        bots: bots.into_iter().map(|bot| bot.as_uuid()).collect(),
                        lead: lead.as_uuid(),
                    },
                })?)?;
                wire::Response::RoomChanged {
                    request: id,
                    room: Self::room_view(receipt.answer)?,
                    replayed: receipt.replayed,
                }
            }
            wire::Command::WorkspaceRooms {
                workspace,
                include_global,
                membership,
                after,
                limit,
            } => {
                let (_, proof) =
                    self.window_scope(owner, WorkspaceId::from_uuid(workspace), include_global)?;
                let membership =
                    Self::membership(owner, proof.as_ref(), after.map(|_| membership))?;
                let page: serde_json::Value = self.scoped_read(
                    owner,
                    Query::WorkspaceRooms {
                        workspace,
                        after,
                        limit,
                    },
                    proof,
                )?;
                let items: Vec<person::Thread> = convert(&page["items"])?;
                wire::Response::WorkspaceRooms {
                    membership,
                    items: items
                        .into_iter()
                        .map(Self::room_view)
                        .collect::<Result<_, _>>()?,
                    next: convert(&page["next"])?,
                }
            }
            wire::Command::ArchiveRoom {
                id,
                thread,
                revision,
            } => room_change(id, thread, revision, person::Lifecycle::Archived, None)?,
            wire::Command::TrashRoom {
                id,
                thread,
                revision,
            } => room_change(id, thread, revision, person::Lifecycle::Trashed, None)?,
            wire::Command::RestoreRoom {
                id,
                thread,
                revision,
                source,
            } => room_change(
                id,
                thread,
                revision,
                person::Lifecycle::Active,
                Some(source),
            )?,
            wire::Command::PurgeRoom {
                id,
                thread,
                revision,
                source,
            } => {
                let receipt: Receipt<person::Purged> = convert(execute(Command::PurgeThread {
                    id,
                    bot: None,
                    thread: thread.as_uuid(),
                    room: Some(person::RoomConfirmation { revision, source }),
                })?)?;
                self.remove_purged_folders(&receipt.answer)?;
                wire::Response::RoomPurged {
                    request: id,
                    thread,
                    replayed: receipt.replayed,
                }
            }
            wire::Command::AssignmentOrigins {
                workspace_id,
                document_id,
                after,
            } => {
                let page = read(Query::AssignmentOrigins {
                    workspace_id,
                    document_id,
                    after,
                })?;
                wire::Response::AssignmentOrigins {
                    items: convert(&page["items"])?,
                    next: convert(&page["next"])?,
                }
            }
            wire::Command::Threads(request) => wire::Response::Threads {
                page: self.workspace_threads(owner, request)?,
            },
            wire::Command::ReferenceSummaries {
                targets,
                workspace: Some(workspace),
                include_global,
            } => {
                let (_, proof) = self.window_scope(owner, workspace, include_global)?;
                #[derive(serde::Deserialize)]
                struct Summaries {
                    stamp: koru_ai_core::bots::queue::Stamp,
                    items: Vec<koru_ai_core::bots::references::ReferenceSummary>,
                }
                let reply: Summaries =
                    self.scoped_read(owner, Query::ThreadSummaries { workspace, targets }, proof)?;
                wire::Response::ReferenceSummaries {
                    stamp: Some(reply.stamp),
                    items: reply.items,
                }
            }
            wire::Command::ReferenceSummaries {
                workspace: None,
                include_global: true,
                ..
            } => return Err(Error::InvalidRequest.into()),
            wire::Command::ReferenceSummaries {
                targets,
                workspace: None,
                include_global: false,
            } => wire::Response::ReferenceSummaries {
                stamp: None,
                items: convert(read(Query::ReferenceSummaries { targets })?)?,
            },
            wire::Command::ThreadArtifacts {
                thread,
                before,
                limit,
            } => {
                let page = read(Query::ThreadArtifacts {
                    thread: thread.as_uuid(),
                    before,
                    limit,
                })?;
                wire::Response::ThreadArtifacts {
                    items: convert(&page["items"])?,
                    next: convert(&page["next"])?,
                }
            }
            wire::Command::PrepareAssignment {
                id,
                assignees,
                entity,
            } => wire::Response::PreparedAssignment {
                thread: convert(execute(Command::PrepareAssignment {
                    id,
                    assignees: assignees.into_iter().map(|bot| bot.as_uuid()).collect(),
                    entity,
                })?)?,
            },
            wire::Command::AddParticipant { id, thread, bot } => {
                let result: Receipt<()> = convert(execute(Command::AddParticipant {
                    id,
                    thread: thread.as_uuid(),
                    bot: bot.as_uuid(),
                })?)?;
                wire::Response::Changed {
                    request: id,
                    replayed: result.replayed,
                }
            }
            wire::Command::RemoveRoomMember { id, thread, bot } => {
                let result: Receipt<()> = convert(execute(Command::RemoveRoomMember {
                    id,
                    thread: thread.as_uuid(),
                    bot: bot.as_uuid(),
                })?)?;
                wire::Response::Changed {
                    request: id,
                    replayed: result.replayed,
                }
            }
            wire::Command::SetRoomLead { id, thread, bot } => {
                let result: Receipt<()> = convert(execute(Command::SetRoomLead {
                    id,
                    thread: thread.as_uuid(),
                    bot: bot.as_uuid(),
                })?)?;
                wire::Response::Changed {
                    request: id,
                    replayed: result.replayed,
                }
            }
            wire::Command::ContinueRoom { id, thread, target } => {
                let result: Receipt<()> = convert(execute(Command::ContinueRoom {
                    id,
                    thread: thread.as_uuid(),
                    target,
                })?)?;
                wire::Response::Changed {
                    request: id,
                    replayed: result.replayed,
                }
            }
            wire::Command::StopRoom { id, thread, target } => {
                let result: Receipt<messages::Stopped> = convert(execute(Command::StopRoom {
                    id,
                    thread: thread.as_uuid(),
                    target,
                })?)?;
                wire::Response::Stopped {
                    request: id,
                    cancelled: result.answer.cancelled,
                    replayed: result.replayed,
                }
            }
            wire::Command::CancelPreparedAssignment { thread } => {
                execute(Command::CancelPreparedAssignment {
                    thread: thread.as_uuid(),
                })?;
                wire::Response::CancelledPreparedAssignment { thread }
            }
            wire::Command::Assign {
                id,
                thread,
                assignees,
                mentions,
                entity,
                instructions,
                supplied_context,
                attachments,
            } => {
                let result: Receipt<messages::Accepted> = convert(execute(Command::Assign {
                    request: messages::assignment::Assignment {
                        id,
                        mentions: mentions.into_iter().map(|bot| bot.as_uuid()).collect(),
                        thread: thread.map(|t| t.as_uuid()),
                        assignees: assignees.into_iter().map(|bot| bot.as_uuid()).collect(),
                        entity,
                        instructions,
                        supplied_context,
                        attachments,
                    },
                })?)?;
                wire::Response::Accepted {
                    request: id,
                    message: result.answer.message,
                    thread: result.answer.thread,
                    sequence: result.answer.sequence,
                    replayed: result.replayed,
                }
            }
            wire::Command::ReconcileOriginLink {
                thread,
                observed_present,
                store_doc_rev,
            } => {
                let result: messages::assignment::OriginLink =
                    convert(execute(Command::ReconcileOriginLink {
                        thread: thread.as_uuid(),
                        observed_present,
                        store_doc_rev,
                    })?)?;
                wire::Response::OriginLink {
                    thread,
                    link_state: result.link_state,
                    link_seq: result.link_seq,
                    link_doc_rev: result.link_doc_rev,
                }
            }
            wire::Command::Cards { thread, after } => {
                let page = read(Query::Cards {
                    thread: thread.as_uuid(),
                    after,
                })?;
                wire::Response::Cards {
                    items: convert(page["items"].clone())?,
                    next: convert(page["next"].clone())?,
                }
            }
            wire::Command::Join { id, thread } => {
                let result: Receipt<Value> = convert(execute(Command::Change {
                    id,
                    action: Change::Join {
                        thread: thread.as_uuid(),
                    },
                })?)?;
                wire::Response::Changed {
                    request: id,
                    replayed: result.replayed,
                }
            }
            wire::Command::Rename {
                id,
                thread,
                revision,
                title,
            } => {
                let result: Receipt<Value> = convert(execute(Command::Change {
                    id,
                    action: Change::RenameThread {
                        thread: thread.as_uuid(),
                        revision,
                        title,
                    },
                })?)?;
                wire::Response::Changed {
                    request: id,
                    replayed: result.replayed,
                }
            }
            wire::Command::Branch {
                id,
                thread,
                branch,
                through,
                title,
            } => {
                let result: Receipt<Value> = convert(execute(Command::Change {
                    id,
                    action: Change::Branch {
                        thread: thread.as_uuid(),
                        branch: branch.as_uuid(),
                        through,
                        title,
                    },
                })?)?;
                wire::Response::Branched {
                    request: id,
                    thread: branch,
                    replayed: result.replayed,
                }
            }
            wire::Command::Attention { thread, after } => {
                let page: koru_bots_engine::operations::AttentionPage =
                    convert(read(Query::OperationAttention {
                        thread: thread.as_uuid(),
                        after: convert(after)?,
                    })?)?;
                wire::Response::Attention {
                    items: convert(page.items)?,
                    next: convert(page.next)?,
                }
            }
            wire::Command::Continue {
                id,
                thread,
                operations,
            } => {
                let result: Receipt<koru_bots_engine::operations::Continued> =
                    convert(execute(Command::Continue {
                        id,
                        thread: thread.as_uuid(),
                        operations: operations
                            .into_iter()
                            .map(|key| koru_bots_engine::operations::Key {
                                scope: owner.user_scope.to_storage(),
                                bot: key.bot,
                                thread: thread.as_uuid(),
                                operation: key.operation,
                            })
                            .collect(),
                    })?)?;
                wire::Response::Continued {
                    request: id,
                    messages: result.answer.messages,
                    replayed: result.replayed,
                }
            }
            wire::Command::Read { thread } => {
                let view: person::ThreadView = convert(read(Query::Thread {
                    thread: thread.as_uuid(),
                })?)?;
                // A held Room needs the same inspectable read-only surface
                // as one without a remaining Bot, including the exact holder.
                let Some(bot) = view.thread.bot.filter(|_| {
                    view.thread.room.is_none() || view.thread.lifecycle == person::Lifecycle::Active
                }) else {
                    let room = Self::room_view(view.thread)?;
                    self.window_workspace(owner, WorkspaceId::from_uuid(room.room.workspace_id))?;
                    return Ok(wire::Response::Room { room });
                };
                let bot = self.bot_view(owner, convert(read(Query::Bot { bot })?)?)?;
                let profile = self.window_profile(owner, bot.home_workspace)?;
                let team: person::Team = convert(read(Query::Team)?)?;
                wire::Response::Read {
                    snapshot: wire::Snapshot {
                        send_workspace: view.send_workspace,
                        conversation: Self::conversation_view(&bot, &view.thread, profile)?,
                        revision: view.thread.revision,
                        settings_revision: view
                            .thread
                            .settings
                            .as_ref()
                            .ok_or(Error::StorageUnavailable)?
                            .revision,
                        room: view.thread.room,
                        paused: bot.paused,
                        team_paused: team.paused,
                        waiting_messages: view.waiting_messages,
                        head_sequence: view.head_sequence,
                        turns: convert(view.turns)?,
                        joined: view.joined,
                        participants: convert(view.participants)?,
                        origin: convert(view.origin)?,
                        context_usage: view
                            .context_usage
                            .filter(|&(_, size)| size > 0)
                            .map(|(used, size)| koru_ai_wire::ReportedContextUsage { used, size }),
                    },
                }
            }
            wire::Command::History { thread, before } => {
                let messages: Vec<wire::Message> = convert(read(Query::RecentHistory {
                    thread: thread.as_uuid(),
                    before,
                })?)?;
                let before = messages.first().map(|m| m.sequence).filter(|s| *s > 1);
                let after = messages.last().map_or(0, |m| m.sequence);
                wire::Response::History {
                    messages,
                    before,
                    after,
                }
            }
            wire::Command::Since { thread, after } => {
                let messages: Vec<wire::Message> = convert(read(Query::History {
                    thread: thread.as_uuid(),
                    after,
                })?)?;
                let after = messages.last().map_or(after, |m| m.sequence);
                wire::Response::History {
                    messages,
                    before: None,
                    after,
                }
            }
            wire::Command::Send {
                workspace,
                from_card,
                id,
                bot,
                mentions,
                thread,
                body,
                in_reply_to,
                attachments,
                references,
            } => {
                let result: Receipt<messages::Accepted> = convert(execute(Command::Send {
                    workspace: workspace.map(|w| w.as_uuid()),
                    from_card,
                    envelope: messages::Envelope {
                        id,
                        mentions: mentions.into_iter().map(|bot| bot.as_uuid()).collect(),
                        to: bot.as_uuid(),
                        thread: Some(thread.as_uuid()),
                        body,
                        in_reply_to,
                        attachments,
                        references,
                        deadline_ms: None,
                        reply_to: messages::ReplyTo::Thread,
                    },
                })?)?;
                wire::Response::Accepted {
                    request: id,
                    message: result.answer.message,
                    thread: result.answer.thread,
                    sequence: result.answer.sequence,
                    replayed: result.replayed,
                }
            }
            wire::Command::Stop { id, turn } => {
                let result: Receipt<messages::Stopped> = convert(execute(Command::Stop {
                    id,
                    turn: convert(turn)?,
                })?)?;
                wire::Response::Stopped {
                    request: id,
                    cancelled: result.answer.cancelled,
                    replayed: result.replayed,
                }
            }
            wire::Command::Observe {
                thread,
                boot,
                after,
            } => {
                let page: koru_bots_engine::observations::Page =
                    convert(execute(Command::Observe {
                        thread: thread.as_uuid(),
                        boot,
                        after,
                    })?)?;
                wire::Response::Observed {
                    boot: page.boot,
                    assign_summary_rev: page.assign_summary_rev,
                    cursor: page.cursor,
                    gap: page.gap,
                    entries: convert(page.entries)?,
                }
            }
            wire::Command::Settings {
                id,
                bot,
                thread,
                revision,
                model,
                mode,
                fast,
                handoff,
            } => {
                let current: person::Bot = convert(read(Query::Bot { bot: bot.as_uuid() })?)?;
                // **Another agent's model: a handoff** (2026-12-01).
                let held: koru_bots_engine::configuration::ConversationSettings =
                    convert(read(Query::ConversationSettings {
                        bot: bot.as_uuid(),
                        thread: thread.as_uuid(),
                    })?)?;
                let target = koru_ai_provider_agent::agent_kind_of(&model.provider)
                    .ok_or(Error::InvalidRequest)?
                    .kind;
                if target != held.configuration.provider
                    || handoff
                        .as_ref()
                        .is_some_and(|choice| choice.account.is_some())
                {
                    let handoff = handoff.ok_or(Error::InvalidRequest)?;
                    return self.hand_off(
                        owner,
                        &execute,
                        HandoffAsk {
                            id,
                            current: &current,
                            held: &held.configuration,
                            thread: thread.as_uuid(),
                            revision,
                            model,
                            handoff,
                        },
                    );
                }
                let configuration = configured(
                    &BotCreationConfig {
                        name: current.definition.name,
                        avatar: current.definition.avatar,
                        model,
                        mode,
                        fast,
                    },
                    None,
                )?;
                let result: Receipt<koru_bots_engine::configuration::ConversationSettings> =
                    convert(execute(Command::Change {
                        id,
                        action: Change::ConversationSettings {
                            bot: bot.as_uuid(),
                            thread: thread.as_uuid(),
                            revision,
                            provider: configuration.provider,
                            selection: configuration.selection,
                        },
                    })?)?;
                wire::Response::Settings {
                    request: id,
                    revision: result.answer.revision,
                    model: model_view(&result.answer.configuration)?,
                    mode: result
                        .answer
                        .configuration
                        .selection
                        .mode
                        .map(|m| m.as_str().to_owned()),
                    fast: result.answer.configuration.selection.fast,
                    replayed: result.replayed,
                }
            }
            wire::Command::Questions { thread } => wire::Response::Questions {
                questions: convert(read(Query::Questions {
                    thread: thread.as_uuid(),
                })?)?,
            },
            wire::Command::Answer {
                id,
                question,
                answer,
            } => {
                let result: Receipt<koru_bots_engine::questions::Accepted> =
                    convert(execute(Command::Answer {
                        id,
                        question,
                        answer: convert(answer)?,
                    })?)?;
                wire::Response::Answered {
                    request: id,
                    question: result.answer.question,
                    continued: result.answer.continued,
                    replayed: result.replayed,
                }
            }
            wire::Command::Reask {
                id,
                thread,
                question,
            } => {
                let result: Receipt<Value> = convert(execute(Command::Change {
                    id,
                    action: Change::Reask {
                        thread: thread.as_uuid(),
                        question,
                    },
                })?)?;
                wire::Response::Changed {
                    request: id,
                    replayed: result.replayed,
                }
            }
            wire::Command::Retry {
                id,
                thread,
                turn,
                expected_generation,
                fresh,
            } => {
                let result: Receipt<Value> = convert(execute(Command::Change {
                    id,
                    action: Change::RetrySetup {
                        thread: thread.as_uuid(),
                        turn,
                        expected_generation,
                        fresh,
                    },
                })?)?;
                wire::Response::Changed {
                    request: id,
                    replayed: result.replayed,
                }
            }
            wire::Command::SaveReply {
                id,
                thread,
                message,
                sequence,
                title,
                document,
            } => {
                let view: person::ThreadView = convert(read(Query::Thread {
                    thread: thread.as_uuid(),
                })?)?;
                let bot = self.bot_view(
                    owner,
                    convert(read(Query::Bot {
                        bot: view.thread.bot.ok_or(Error::NotAllowed)?,
                    })?)?,
                )?;
                // The Bot's own workspace, where its Role and Memory live.
                let workspace = bot.home_workspace;
                let profile = self.window_profile(owner, workspace)?;
                // The engine's copy of one published Bot reply, read under
                // the owner's authority: never words the window supplies.
                let page: Vec<wire::Message> = convert(read(Query::History {
                    thread: thread.as_uuid(),
                    after: sequence.saturating_sub(1),
                })?)?;
                let reply = page
                    .into_iter()
                    .find(|m| {
                        m.id == message
                            && m.sequence == sequence
                            && m.kind == "words"
                            && !m.sender.starts_with("person:")
                    })
                    .ok_or(Error::InvalidRequest)?;
                let (workspace, title) = self.save_words(
                    owner,
                    workspace,
                    profile,
                    id,
                    document,
                    &title,
                    &format!("{}\n{message}", thread.as_uuid()),
                    &reply.content.body,
                )?;
                wire::Response::Saved {
                    request: id,
                    document,
                    workspace: workspace.as_uuid(),
                    title,
                }
            }
        })
    }
}

impl Gateway {
    /// One Bot's published words saved as a document in `workspace`, under
    /// the strict reply creation: `request` and `document` are the person's
    /// save, `source` names what was saved for the request's hash. A retry
    /// finds the page it made; another request cannot claim it.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::bots_engine) fn save_words(
        &self,
        owner: BotOwner,
        workspace: WorkspaceId,
        profile: koru_ai_core::ProfileId,
        request: Uuid,
        document: Uuid,
        title: &str,
        source: &str,
        words: &str,
    ) -> Result<(WorkspaceId, String), Error> {
        use koru_ai_core::bots::{BotRolePlacement, BotRoleSeed, validate_role_text};
        let title = title.trim().to_owned();
        validate_role_text(&title, words).map_err(authority_error)?;
        let seed = BotRoleSeed {
            owner,
            workspace,
            profile,
            title: title.clone(),
            candidate: DocumentId::from_uuid(document),
            request_key: request.to_string(),
            request_hash: blake3::hash(format!("{source}\n{title}").as_bytes())
                .to_hex()
                .to_string(),
            seed: koru_import_markdown::document_snapshot(
                koru_core::WorkspaceId::from_uuid(workspace.as_uuid()),
                &title,
                words,
            )
            .map_err(|_| Error::InvalidRequest)?,
        };
        let proof = self
            .authority
            .create_reply_page(&seed)
            .map_err(|error| match error {
                BotError::Conflict => Error::Conflict,
                other => authority_error(other),
            })?;
        // Another request's page under this candidate, or this request's
        // page since removed, is not a saved reply.
        if !proof.saved_reply(&seed) {
            return Err(Error::Conflict);
        }
        if proof.placement != BotRolePlacement::Live {
            return Err(Error::NotAllowed);
        }
        Ok((workspace, title))
    }
}

/// One handoff request, as [`Gateway::hand_off`] takes it.
struct HandoffAsk<'a> {
    id: Uuid,
    current: &'a person::Bot,
    held: &'a koru_bots_engine::configuration::Configuration,
    thread: Uuid,
    revision: u64,
    model: koru_ai_core::ModelSelection,
    handoff: wire::Handoff,
}

impl Gateway {
    /// **Move a conversation to another agent** (2026-12-01): while it
    /// works, refuse with `turn_running`; first ask its agent for a note,
    /// unless skipped or it cannot run; then write the handoff file in the
    /// Bot's folder and switch. The same request, sent again, carries on
    /// from where it stands.
    fn hand_off(
        &self,
        owner: BotOwner,
        execute: &impl Fn(Command) -> Result<Value, Refusal>,
        ask: HandoffAsk<'_>,
    ) -> Result<wire::Response, Refusal> {
        use koru_bots_engine::handoff;
        let HandoffAsk {
            id,
            current,
            held,
            thread,
            revision,
            model,
            handoff: choice,
        } = ask;
        let bot = current.id;
        // Mode and Fast belong to an agent: a same-provider account switch
        // keeps the conversation's own; another agent starts on the Bot's
        // own when returning to the Bot's agent, else on its defaults.
        let same_provider = koru_ai_provider_agent::agent_kind_of(&model.provider)
            .is_some_and(|kind| kind.kind == held.provider);
        let on_bots_agent = koru_ai_provider_agent::agent_kind_of(&model.provider)
            .is_some_and(|kind| kind.kind == current.definition.configuration.provider);
        let source = if same_provider {
            Some(&held.selection)
        } else if on_bots_agent {
            Some(&current.definition.configuration.selection)
        } else {
            None
        };
        let configuration = configured(
            &BotCreationConfig {
                name: current.definition.name.clone(),
                avatar: current.definition.avatar,
                model,
                mode: source.and_then(|sel| sel.mode.as_ref().map(|mode| mode.as_str().to_owned())),
                fast: source.and_then(|sel| sel.fast),
            },
            None,
        )?;
        let state: handoff::State = self.person_read(owner, Query::Handoff { bot, thread })?;
        if state.working {
            return Err(Error::TurnRunning.into());
        }
        let lines: Vec<handoff::Line> =
            self.person_read(owner, Query::HandoffTranscript { bot, thread })?;
        // A conversation its agent never answered has nothing to hand over.
        let answered = lines
            .iter()
            .any(|line| matches!(line.sender, handoff::Sender::Bot { .. }));
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_millis() as i64);
        // An outgoing account that is already out of quota or needs sign-in
        // cannot write a handoff note; skip straight to exporting the
        // conversation transcript and switching.
        let outgoing_unusable = {
            let kind = held.provider.as_str();
            if koru_agent_accounts::supported(kind) {
                let accounts = koru_agent_accounts::Accounts::in_root(&self.root);
                let bot_id = bot.hyphenated().to_string();
                let registry = accounts.read();
                let holder = Some(koru_agent_accounts::Holder::Bot(&bot_id));
                let current_account = registry.chosen(kind, holder);
                registry.launch_account_for(kind, holder).is_err()
                    || koru_agent_accounts::live_usage::is_exhausted(
                        accounts.sessions_dir(),
                        kind,
                        current_account,
                        now_ms,
                    )
            } else {
                false
            }
        };
        // A paused Bot runs no turn, and an exhausted or signed-out account
        // cannot write a note: export the transcript and switch directly.
        if answered
            && !choice.skip_note
            && !state.stuck
            && !state.paused
            && !outgoing_unusable
            && state.note.is_none()
        {
            execute(Command::Change {
                id: Uuid::new_v5(&id, b"handoff-note"),
                action: Change::HandoffNote {
                    bot,
                    thread,
                    revision,
                    from: choice.from,
                    to: choice.to,
                },
            })?;
            return Ok(wire::Response::HandoffWriting { request: id });
        }
        let note = state.note.and_then(|note| note.reply);
        // The file: the note and the conversation so far, with each
        // reply's tools. A switch never waits on it: without it, the new
        // agent still reads the conversation itself.
        let turns: Vec<Uuid> = lines.iter().filter_map(|line| line.turn).collect();
        let tools = koru_bots_engine::bot_database::tool_calls(&self.root, bot, &turns)
            .unwrap_or_else(|error| {
                tracing::warn!(target: "koru::bots", event = "handoff.tools_unread", %error);
                Default::default()
            });
        let folder = current
            .definition
            .configuration
            .working_folder
            .as_deref()
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| koru_bots_engine::folders::managed_path(&self.root, bot));
        let file = handoff::File {
            from: &choice.from,
            to: &choice.to,
            note: note.as_deref(),
            lines: &lines,
            tools: &tools,
            now_ms,
        };
        // By its full path: the chat opens it, and the agent reads it, from
        // wherever they are.
        let path = handoff::write(&folder, &file)
            .inspect_err(|error| {
                tracing::warn!(target: "koru::bots", event = "handoff.file_unwritten", %error);
            })
            .ok()
            .map(|relative| {
                relative
                    .split('/')
                    .fold(folder.clone(), |path, part| path.join(part))
                    .display()
                    .to_string()
            });
        // Pin the Bot's new account atomically right before SwitchAgent runs
        // (after any HandoffNote turn on the previous account has completed),
        // so any interrupted stuck turn immediately re-admits on the new
        // account rather than racing with the UI.
        if let Some(account) = choice.account.as_ref() {
            let target_id = match account {
                wire::HandoffAccount::SystemDefault => None,
                wire::HandoffAccount::Account { id } => Some(id.as_str()),
            };
            let accounts = koru_agent_accounts::Accounts::in_root(&self.root);
            let bot_id = bot.hyphenated().to_string();
            let kind = configuration.provider.as_str();
            if koru_agent_accounts::supported(kind)
                && let Err(error) =
                    accounts.pin(kind, koru_agent_accounts::Holder::Bot(&bot_id), target_id)
            {
                tracing::warn!(
                    target: "koru::accounts",
                    %error,
                    kind,
                    "handoff account pin failed"
                );
            }
        }
        let account_switch = same_provider && choice.account.is_some();
        let result: Receipt<koru_bots_engine::configuration::ConversationSettings> =
            convert(execute(Command::Change {
                id: Uuid::new_v5(&id, b"handoff-switch"),
                action: Change::SwitchAgent {
                    bot,
                    thread,
                    revision,
                    provider: configuration.provider,
                    selection: configuration.selection,
                    from: choice.from,
                    to: choice.to,
                    handoff: path,
                    note: note.is_some(),
                    account_switch,
                },
            })?)?;
        Ok(wire::Response::Settings {
            request: id,
            revision: result.answer.revision,
            model: model_view(&result.answer.configuration)?,
            mode: result
                .answer
                .configuration
                .selection
                .mode
                .map(|m| m.as_str().to_owned()),
            fast: result.answer.configuration.selection.fast,
            replayed: result.replayed,
        })
    }
}
