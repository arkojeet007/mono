// SPDX-License-Identifier: MPL-2.0
//! The shared surface's adapter for engine-owned conversations.
use super::*;
use koru_ai_wire::bot_threads::{Command as C, Response as R};

#[cfg(test)]
pub(crate) mod tests;

/// How soon a handoff is asked again while it waits.
const HANDOFF_RESEND: Duration = Duration::from_secs(3);

impl ChatSurface {
    pub(crate) fn managed_send_workspace(&self) -> Option<WorkspaceId> {
        use koru_ai_core::bots::SendWorkspace;
        match self.managed.as_ref()?.snapshot.send_workspace? {
            SendWorkspace::Window => self.bot_request_workspace,
            SendWorkspace::Fixed(workspace) => Some(workspace),
        }
    }

    /// The same authorized projection that drives the transcript and inline
    /// picker also drives the containing pane's membership and lead controls.
    pub fn room_info(&self) -> Option<&koru_ai_core::bots::references::RoomInfo> {
        self.managed.as_ref()?.snapshot.room.as_ref()
    }

    pub fn room_revision(&self) -> Option<u64> {
        Some(self.managed.as_ref()?.snapshot.revision)
    }

    pub fn take_room_changed(&mut self) -> bool {
        self.managed
            .as_mut()
            .is_some_and(|s| std::mem::take(&mut s.room_changed))
    }

    /// Invalidate the existing reader after a pane mutation. No additional
    /// polling job or gateway read on the UI thread.
    pub fn refresh_room(&mut self) {
        if let Some(state) = &mut self.managed {
            state.request_full_refresh(Instant::now());
        }
    }

    pub(crate) fn update_room_mention_choices(&mut self) {
        let Some(room) = self.room_info() else { return };
        let mut choices: Vec<_> = room
            .participants
            .iter()
            .filter(|member| member.active && !member.deleted)
            .map(|member| ExtraChoice {
                id: member.bot_id.to_string(),
                face: member
                    .avatar
                    .or_else(|| self.bot_faces.get(&member.bot_id).copied()),
                title: member.name.clone(),
                note: None,
                folder: None,
            })
            .collect();
        if !choices.is_empty() {
            choices.push(ExtraChoice {
                id: koru_editor::components::entity_picker::ROOM_EVERYONE.into(),
                face: None,
                title: koru_i18n::t(self.lang, koru_i18n::Key::RoomMentionEveryone).into(),
                note: Some("@all".into()),
                folder: None,
            });
        }
        self.composer.set_extras(&ExtraSection {
            label: koru_i18n::t(self.lang, koru_i18n::Key::BotsMentionKind).into(),
            role: koru_core::attributes::ROLE_BOT.into(),
            icon: Some(koru_draw::icons::ROBOT),
            choices,
            ..Default::default()
        });
    }

    fn sync_room_choices(&mut self) {
        if self.room_info().is_none() {
            return;
        }
        self.set_bot_faces(self.bot_faces.clone());
        self.update_room_mention_choices();
    }

    /// **A refused switch to another agent**: while the conversation works
    /// it is sent again shortly; any other refusal ends it, said as the
    /// chat says refusals.
    fn failed_handoff(
        &mut self,
        thread: ChatId,
        command: &C,
        failure: &koru_ai_wire::Failure,
    ) -> bool {
        let C::Settings {
            id,
            handoff: Some(_),
            ..
        } = command
        else {
            return false;
        };
        let words = self.failure_words(failure);
        let Some(state) = self
            .managed
            .as_mut()
            .filter(|state| state.thread() == thread)
        else {
            return false;
        };
        let Some(handoff) = state.handoff.as_mut().filter(|h| h.id() == Some(*id)) else {
            return true;
        };
        if failure.code == "bot_working" || failure.retryable {
            handoff.resend_at = Some(Instant::now() + HANDOFF_RESEND);
        } else {
            state.handoff = None;
            self.status = Some(words);
        }
        self.waiting = false;
        self.refresh_handoff_line();
        true
    }

    /// The footer's words for a switch on its way, kept as the switch
    /// changes ([`Self::managed_line`]).
    pub(crate) fn refresh_handoff_line(&mut self) {
        self.handoff_line = self.managed.as_ref().and_then(|state| {
            let handoff = state.handoff.as_ref()?;
            let (from, to) = handoff.names();
            Some(if handoff.writing {
                koru_i18n::fill(
                    koru_i18n::t(self.lang, koru_i18n::Key::BotsHandoffWriting),
                    &[from, to],
                )
            } else {
                koru_i18n::fill(
                    koru_i18n::t(self.lang, koru_i18n::Key::BotsHandoffWaiting),
                    &[to],
                )
            })
        });
    }

    pub(crate) fn managed_line(&self) -> Option<&str> {
        let state = self.managed.as_ref()?;
        // **A switch on its way** (2026-12-01): what it waits for.
        if let Some(line) = &self.handoff_line {
            return Some(line);
        }
        // A turn that could not start comes first: its line carries the
        // only way on (Retry, Start new, Stop), and a turn that never
        // started has no live reply for the gap line to speak of.
        let key = if self.memory_in_trash_start().is_some() {
            koru_i18n::Key::BotsEngineMemoryInTrash
        } else if self.auth_required_start().is_some() {
            koru_i18n::Key::BotsEngineAuthRequired
        } else if let Some(key) = self.failed_start_line_key() {
            key
        } else if self.unsupported_start().is_some() {
            koru_i18n::Key::BotsEngineAgentUnsupported
        } else if state.retry_send {
            koru_i18n::Key::BotsEngineSendUncertain
        } else if state.gap {
            koru_i18n::Key::BotsEngineLiveGap
        } else if state.snapshot.team_paused {
            koru_i18n::Key::BotsTeamPausedLine
        } else if state.snapshot.paused {
            koru_i18n::Key::BotsPaused
        } else if self.managed_waiting() && self.waiting_line_fresh(Instant::now()) {
            koru_i18n::Key::BotsEngineWaiting
        } else {
            return None;
        };
        Some(koru_i18n::t(self.lang, key))
    }

    /// Whether the Bot has words of the person's it has not started on.
    fn managed_waiting(&self) -> bool {
        self.managed.as_ref().is_some_and(|state| {
            state.snapshot.waiting_messages > 0
                && !state.running()
                && !state
                    .snapshot
                    .room
                    .as_ref()
                    .is_some_and(|r| r.pause_target.is_some())
        })
    }

    /// Whether *Waiting to start…* is still news: it has not been up for
    /// [`WAITING_LINE_FOR`] yet. A wait the clock has not seen yet is news.
    fn waiting_line_fresh(&self, now: Instant) -> bool {
        self.managed_waiting_since
            .is_none_or(|since| now.saturating_duration_since(since) < WAITING_LINE_FOR)
    }

    /// Start the waiting line's clock when a wait begins, and clear it when
    /// the wait ends, so the next wait says so again. `true` when the line
    /// changed: shown, or gone at the end of its time.
    pub(crate) fn maintain_waiting_line(&mut self, now: Instant) -> bool {
        if !self.managed_waiting() {
            return self
                .managed_waiting_since
                .take()
                .is_some_and(|since| now.saturating_duration_since(since) < WAITING_LINE_FOR);
        }
        match self.managed_waiting_since {
            None => {
                self.managed_waiting_since = Some(now);
                true
            }
            Some(since) => {
                let elapsed = now.saturating_duration_since(since);
                // The one tick that takes it down.
                elapsed >= WAITING_LINE_FOR
                    && elapsed < WAITING_LINE_FOR + std::time::Duration::from_secs(1)
            }
        }
    }

    /// **Send `text` to the Bot as the person's message**, as the composer
    /// would, leaving whatever is drafted in the composer where it is: the
    /// quick setup's role, after its Save (2026-11-23), so the Bot answers
    /// it. `false` outside a Bot's own conversation, or for nothing to send.
    pub fn send_to_bot(&mut self, text: &str) -> bool {
        if self.bot_move.locked() {
            return false;
        }
        let Some(state) = &self.managed else {
            return false;
        };
        let workspace = self.managed_send_workspace();
        if text.trim().is_empty()
            || self.observing_bot_thread()
            || (state.snapshot.send_workspace.is_some() && workspace.is_none())
        {
            return false;
        }
        let thread = state.thread();
        let bot = state.snapshot.conversation.label.bot_id;
        self.queue_command(Command::Engine {
            thread,
            command: C::Send {
                workspace,
                from_card: None,
                mentions: Vec::new(),
                id: uuid::Uuid::new_v4(),
                bot,
                thread,
                body: text.to_owned(),
                in_reply_to: None,
                attachments: vec![],
                references: vec![],
            },
        })
    }

    /// The side pane may release an idle reader only after the person's
    /// text, uploads, queued inputs and sends have all left this surface.
    pub fn has_unsent_draft(&self) -> bool {
        self.composer_has_content()
            || !self.composer.text().is_empty()
            || self.composer.composing()
            || self.shown_queue().is_some()
            || self.sent_message.is_some()
            || self.staged_embedded_send.is_some()
            || !self.managed_outbox.is_empty()
            || self
                .managed
                .as_ref()
                .is_some_and(|s| s.pending_send.is_some())
    }

    pub(crate) fn leave_managed(&mut self) {
        self.review = Default::default();
        self.close_bot_work();
        self.managed_cards.clear();
        if let Some(mut state) = self.managed.take() {
            if state.snapshot.room.is_some() {
                self.composer.set_extras(&ExtraSection::default());
            }
            let thread = state.thread();
            if let Some(command) = state.pending_send.take() {
                self.managed_outbox
                    .insert(thread, (command, self.sent_message.take()));
            }
            if let Some(handoff) = state.handoff.take() {
                self.managed_handoffs.insert(thread, handoff);
            }
            self.pending_user = None;
            self.pending_user_tiles.clear();
            self.transcript = None;
            self.messages_dirty = true;
        }
        self.handoff_line = None;
        self.handoff_choice = None;
    }

    pub(crate) fn managed_command(&mut self, command: Command) -> Option<Command> {
        let Some(state) = &self.managed else {
            return Some(command);
        };
        let thread = state.thread();
        let bot = state.snapshot.conversation.label.bot_id;
        let chat = &state.snapshot.conversation.chat;
        let command = match command {
            Command::Branch(..)
            | Command::Engine {
                command: C::Branch { .. },
                ..
            } => return None,
            Command::Send(request) => {
                if self.bot_move.locked() {
                    return None;
                }
                // These inputs need their engine carrier before they can be
                // admitted. Never silently discard part of a person's send.
                let workspace = self
                    .sent_message
                    .as_ref()
                    .filter(|s| s.chat == thread)
                    .map_or_else(|| self.managed_send_workspace(), |s| s.bot_workspace);
                if request.chat_id != thread
                    || (state.snapshot.send_workspace.is_some() && workspace.is_none())
                    || request.answers.is_some()
                    || request.system_prompt_override.is_some()
                {
                    self.status = Some(
                        koru_i18n::t(self.lang, koru_i18n::Key::BotsConversationUnavailable).into(),
                    );
                    return None;
                }
                let mut references = request
                    .explicit_refs
                    .into_iter()
                    .map(serde_json::to_value)
                    .collect::<Result<Vec<_>, _>>()
                    .ok()?;
                references.extend(
                    request
                        .skills
                        .into_iter()
                        .map(|name| serde_json::json!({"kind": "skill", "name": name})),
                );
                let mentions = match self
                    .sent_message
                    .as_ref()
                    .filter(|sent| sent.chat == thread)
                    .zip(state.snapshot.room.as_ref())
                {
                    Some((sent, room)) => {
                        let Some(ids) = sent.composer.room_mentions(room) else {
                            self.status =
                                Some(koru_i18n::t(self.lang, koru_i18n::Key::RoomChatStale).into());
                            return None;
                        };
                        ids
                    }
                    None => Vec::new(),
                };
                C::Send {
                    workspace,
                    from_card: None,
                    mentions,
                    id: request.operation_id,
                    bot,
                    thread,
                    body: request.markdown,
                    in_reply_to: self
                        .sent_message
                        .as_ref()
                        .filter(|sent| sent.chat == thread)
                        .and_then(|sent| sent.routine_context.as_ref())
                        .filter(|context| !context.detail.item.card.is_nil())
                        .map(|context| context.detail.item.card),
                    attachments: request
                        .attachment_ids
                        .into_iter()
                        .map(|id| serde_json::json!(id.as_uuid()))
                        .collect(),
                    references,
                }
            }
            // **Another agent's model or a staged account switch: a handoff**:
            // the old agent writes its note (unless skipped), then the
            // conversation moves to the new agent and/or account.
            Command::UpdateModel(id, request)
                if id == thread
                    && (request.model.provider != chat.current_model.provider
                        || self
                            .handoff_choice
                            .as_ref()
                            .is_some_and(|choice| choice.account.is_some())) =>
            {
                let same_provider = request.model.provider == chat.current_model.provider;
                let from = if same_provider {
                    self.active_account_label(&chat.current_model.provider)
                        .unwrap_or_else(|| self.model_name(&chat.current_model))
                } else {
                    self.model_name(&chat.current_model)
                };
                let to = if same_provider {
                    self.handoff_choice
                        .as_ref()
                        .and_then(|choice| choice.account_label.clone())
                        .unwrap_or_else(|| self.model_name(&request.model))
                } else {
                    self.model_name(&request.model)
                };
                let account = self
                    .handoff_choice
                    .as_ref()
                    .and_then(|choice| choice.account.as_ref())
                    .map(|account| match account {
                        Some(id) => {
                            koru_ai_wire::bot_threads::HandoffAccount::Account { id: id.clone() }
                        }
                        None => koru_ai_wire::bot_threads::HandoffAccount::SystemDefault,
                    });
                C::Settings {
                    id: uuid::Uuid::new_v4(),
                    bot,
                    thread,
                    revision: state.snapshot.settings_revision,
                    handoff: Some(koru_ai_wire::bot_threads::Handoff {
                        from,
                        to,
                        // The picker's note toggle, turned off.
                        skip_note: self
                            .handoff_choice
                            .as_ref()
                            .is_some_and(|choice| !choice.note),
                        account,
                    }),
                    model: request.model,
                    // Mode and Fast are the old agent's on a provider switch;
                    // preserved on a same-provider account switch.
                    mode: if same_provider {
                        chat.agent_mode.clone()
                    } else {
                        None
                    },
                    fast: if same_provider { chat.agent_fast } else { None },
                }
            }
            Command::UpdateModel(id, request) if id == thread => C::Settings {
                id: uuid::Uuid::new_v4(),
                bot,
                thread,
                revision: state.snapshot.settings_revision,
                model: request.model,
                mode: chat.agent_mode.clone(),
                fast: chat.agent_fast,
                handoff: None,
            },
            Command::UpdateAgentSettings(id, request) if id == thread => C::Settings {
                id: uuid::Uuid::new_v4(),
                bot,
                thread,
                revision: state.snapshot.settings_revision,
                model: chat.current_model.clone(),
                mode: request.mode.or_else(|| chat.agent_mode.clone()),
                fast: request.fast.or(chat.agent_fast),
                handoff: None,
            },
            Command::Retry(id, request) if id == thread => {
                let turn = state.snapshot.turns.iter().find(|turn| {
                    turn.reply_message == Some(request.message_id.as_uuid())
                        && turn.state == "needs_you"
                        && turn.details.get("setup_failure").is_some()
                })?;
                C::Retry {
                    expected_generation: None,
                    fresh: false,
                    id: request.operation_id,
                    thread,
                    turn: turn.id,
                }
            }
            other => return Some(other),
        };
        // A new choice replaces a switch on its way; a handoff is kept to
        // be sent again until the conversation has moved.
        if let (Some(state), C::Settings { handoff, .. }) = (&mut self.managed, &command) {
            state.handoff = handoff.as_ref().map(|_| crate::managed::Handoff {
                command: command.clone(),
                writing: false,
                resend_at: None,
            });
            self.refresh_handoff_line();
        }
        Some(Command::Engine { thread, command })
    }

    /// **A model as the chip names it**: its agent and its listed name.
    pub(crate) fn model_name(&self, model: &ModelSelection) -> String {
        if agents::is_agent_provider(&model.provider) {
            let agents = self
                .settings
                .as_ref()
                .map(|settings| settings.agents.as_slice())
                .unwrap_or_default();
            agents::agent_chip_label(
                agents,
                &model.provider,
                &model.requested_model,
                self.listed_agent_models(&model.provider),
            )
        } else {
            model.requested_model.clone()
        }
    }

    pub(crate) fn managed_opened(&mut self, mut opened: managed::Opened) -> bool {
        if self
            .owned
            .as_ref()
            .is_some_and(|owned| owned.chat != opened.snapshot.conversation.chat.id)
        {
            return false;
        }
        let now = Instant::now();
        let mut state = managed::State::new(&mut opened, now);
        if self.room_info().is_some() && state.snapshot.room.is_none() {
            self.composer.set_extras(&ExtraSection::default());
        }
        if let Some(old) = self
            .managed
            .take()
            .filter(|old| old.thread() == state.thread())
        {
            state.pending_send = old.pending_send;
            state.retry_send = state.pending_send.is_some();
            if old.navigation.pending.is_some() {
                state.navigation.pending = old.navigation.pending;
                state.navigation.retry = Some(now);
            }
            if old.attention.pending.is_some() {
                state.attention = old.attention;
                state.attention.retry = Some(now);
            }
            if let Some(mut handoff) = old.handoff {
                handoff.resend_at = Some(now);
                state.handoff = Some(handoff);
            }
        }
        if state.handoff.is_none()
            && let Some(mut handoff) = self.managed_handoffs.remove(&state.thread())
        {
            handoff.resend_at = Some(now);
            state.handoff = Some(handoff);
        }
        if let Some((command, sent)) = self.managed_outbox.remove(&state.thread()) {
            state.pending_send = Some(command);
            state.retry_send = true;
            self.sent_message = sent;
        }
        let transcript = state.transcript();
        self.managed = Some(state);
        self.sync_room_choices();
        self.refresh_handoff_line();
        self.unavailable = None;
        let pending_user = self.pending_user.take();
        let changed = if let Some(settings) = opened.settings {
            self.apply_update(Update::Boot {
                settings,
                chats: vec![],
                transcript: Some(transcript),
                link_missing: false,
                destinations: vec![],
                destination_error: None,
            })
        } else {
            self.apply_update(Update::Transcript(transcript))
        };
        if self
            .managed
            .as_ref()
            .is_some_and(|s| s.pending_send.is_some())
        {
            self.pending_user =
                pending_user.or_else(|| self.sent_message.as_ref().map(|s| s.markdown.clone()));
        }
        self.resume_reviews();
        changed
    }

    pub(crate) fn managed_refreshed(&mut self, update: managed::Refreshed) -> bool {
        let previous_status = self.chat_status(false);
        let Some(state) = &mut self.managed else {
            return false;
        };
        if update.snapshot.conversation.chat.id != state.thread() {
            return false;
        }
        let arrivals = update
            .messages
            .iter()
            .filter(|message| {
                message.sequence > state.after
                    && message.kind == "words"
                    && message.sender.parse::<uuid::Uuid>().is_ok()
            })
            .count() as u32;
        let now = Instant::now();
        self.review
            .observe_revision(update.feed.boot, update.feed.summary_rev);
        let membership_changed = state.snapshot.room.as_ref().map(|r| &r.participants)
            != update.snapshot.room.as_ref().map(|r| &r.participants);
        let changed = state.refresh(update, now);
        // If the outgoing agent was writing a handoff note and its turn has
        // now finished or failed (e.g. hit its usage limit), immediately
        // re-send the switch so the gateway exports the transcript and moves
        // to the new account/agent without stalling on the failed note turn.
        let bot_id = state.snapshot.conversation.label.bot_id.as_uuid();
        let stuck_on_failure = state
            .snapshot
            .turns
            .iter()
            .filter(|turn| turn.bot == bot_id)
            .max_by_key(|turn| turn.generation)
            .is_some_and(|turn| {
                turn.state == "needs_you" && turn.details.get("setup_failure").is_some()
            });
        let ready_to_finish_handoff =
            stuck_on_failure || (!state.running() && state.snapshot.waiting_messages == 0);
        if let Some(handoff) = state.handoff.as_mut()
            && handoff.writing
            && ready_to_finish_handoff
        {
            handoff.resend_at = Some(now);
        }
        if let Some(notice) = state.notice.take() {
            self.status = Some(notice);
        }
        if !changed {
            self.refresh_reviews();
            return false;
        }
        let history_changed = state.history_changed;
        if history_changed {
            let mut next = state.transcript();
            if let Some(old) = &self.transcript
                && old.chat.current_model == next.chat.current_model
            {
                next.reasoning_control = old.reasoning_control.clone();
                next.agent_commands = old.agent_commands.clone();
            }
            self.sent_inputs.retain(|sent| {
                sent.chat != next.chat.id
                    || sent
                        .message_id
                        .is_none_or(|id| !next.messages.iter().any(|m| m.id == id))
            });
            self.transcript = Some(next);
        } else if let Some(transcript) = &mut self.transcript {
            transcript.chat = state.snapshot.conversation.chat.clone();
        }
        self.replies_finished = self.replies_finished.saturating_add(arrivals);
        if membership_changed {
            if self.room_info().is_some() {
                self.sync_room_choices();
            } else {
                self.composer.set_extras(&ExtraSection::default());
            }
        }
        // The host refreshes the roster on activity, including a fast reply
        // whose start and finish both happened between two observations.
        if history_changed || previous_status != self.chat_status(false) {
            self.note_activity();
        }
        self.messages_dirty = true;
        self.refresh_reviews();
        true
    }

    pub(crate) fn managed_observed(&mut self, thread: ChatId, feed: managed::Feed) -> bool {
        let Some(state) = &mut self.managed else {
            return false;
        };
        if state.thread() != thread {
            return false;
        }
        let refresh = self.review.observe_revision(feed.boot, feed.summary_rev);
        let changed = state.observe_fast(feed, Instant::now());
        if let Some(notice) = state.notice.take() {
            self.status = Some(notice);
        }
        if changed && let Some(transcript) = &mut self.transcript {
            transcript.tool_activities = state.tools.rows();
        }
        if refresh {
            self.refresh_reviews();
        }
        if !changed {
            return false;
        }
        self.messages_dirty = true;
        true
    }

    pub(crate) fn managed_reply(&mut self, thread: ChatId, reply: R) -> bool {
        if let R::Changed { request, .. } | R::Stopped { request, .. } = &reply
            && self.room_pause_receipt(thread, *request)
        {
            return true;
        }
        if let R::Answered {
            request, question, ..
        } = &reply
            && self.assignment_answered(thread, *request, *question)
        {
            return true;
        }
        if matches!(reply, R::Saved { .. }) {
            return self.saved_bot_reply(thread, &reply);
        }
        self.settle_managed_attention(thread, &reply);
        self.settle_managed_request(thread, &reply);
        let Some(state) = &mut self.managed else {
            return false;
        };
        if state.thread() != thread {
            return false;
        }
        let accepted = matches!(reply, R::Accepted { .. });
        let mut accepted_context = None;
        let receipt = match &reply {
            R::Changed { request, .. }
            | R::Branched { request, .. }
            | R::Stopped { request, .. } => Some(*request),
            _ => None,
        };
        let pending = match &state.navigation.pending {
            Some(
                C::Join { id, .. }
                | C::Branch { id, .. }
                | C::Stop { id, .. }
                | C::AddParticipant { id, .. },
            ) => Some(*id),
            _ => None,
        };
        if matches!(&reply, R::Branched { .. }) && receipt != pending {
            return false;
        }
        if receipt.is_some() && receipt == pending {
            if let Some(C::AddParticipant { bot, .. }) = &state.navigation.pending {
                state.navigation.accepted_member = Some(*bot);
            }
            state.navigation.pending = None;
            state.navigation.retry = None;
        }
        match reply {
            R::Branched { thread: branch, .. } => {
                let label = &state.snapshot.conversation.label;
                state.navigation.open = Some((label.bot_id, label.bot_name.clone(), branch));
            }
            R::History {
                messages, before, ..
            } => {
                if !state.history_pending {
                    return false;
                }
                state.history_pending = false;
                state.before = before;
                for message in messages {
                    state.ingest(message);
                }
                let mut transcript = state.transcript();
                if let Some(old) = &self.transcript {
                    transcript.reasoning_control = old.reasoning_control.clone();
                    transcript.agent_commands = old.agent_commands.clone();
                }
                self.transcript = Some(transcript);
            }
            R::Accepted {
                request,
                message,
                thread: accepted_thread,
                ..
            } => {
                if accepted_thread != thread.as_uuid()
                    || !matches!(&state.pending_send,
                    Some(C::Send { id, .. }) if *id == request)
                {
                    return false;
                }
                state.pending_send = None;
                state.retry_send = false;
                if let Some(sent) = self
                    .sent_inputs
                    .iter_mut()
                    .rev()
                    .find(|sent| sent.chat == thread && sent.message_id.is_none())
                {
                    sent.message_id = Some(MessageId::from_uuid(message));
                }
                accepted_context = self
                    .sent_message
                    .take()
                    .and_then(|sent| sent.routine_context);
                self.pending_user = None;
                self.pending_user_tiles.clear();
                self.pulse = None;
                // An accepted input is not evidence that any worker runs.
                self.attempt = None;
                self.pending_assistant_message_id = None;
            }
            // The old agent writes its note: ask again shortly.
            R::HandoffWriting { request } => {
                let Some(handoff) = state.handoff.as_mut().filter(|h| h.id() == Some(request))
                else {
                    return false;
                };
                handoff.writing = true;
                handoff.resend_at = Some(Instant::now() + HANDOFF_RESEND);
            }
            R::Settings {
                request,
                revision,
                model,
                mode,
                fast,
                ..
            } => {
                if state
                    .handoff
                    .as_ref()
                    .is_some_and(|handoff| handoff.id() == Some(request))
                {
                    state.handoff = None;
                }
                if revision >= state.snapshot.settings_revision {
                    state.snapshot.settings_revision = revision;
                    let chat = &mut state.snapshot.conversation.chat;
                    chat.current_model = model;
                    chat.agent_mode = mode;
                    chat.agent_fast = fast;
                    if let Some(transcript) = &mut self.transcript {
                        transcript.chat = chat.clone();
                    }
                }
            }
            R::Stopped { .. } => self.queues.pause(thread),
            R::Answered { .. } | R::Changed { .. } | R::Continued { .. } => {}
            _ => return false,
        }
        state.request_full_refresh(Instant::now());
        self.waiting = false;
        self.status = None;
        self.messages_dirty = true;
        self.refresh_handoff_line();
        if accepted {
            if let Some(context) = accepted_context {
                self.accepted_review_context(&context);
            }
            self.note_activity();
            if !self.reply_busy() && !self.queues.is_paused(thread) {
                self.send_queue_head();
            }
        }
        true
    }

    pub(crate) fn managed_failed(
        &mut self,
        thread: ChatId,
        command: C,
        failure: koru_ai_wire::Failure,
    ) -> bool {
        if let C::ContinueRoom { id, target, .. } | C::StopRoom { id, target, .. } = &command
            && self.assignment_answer_failed(thread, *id, *target, &failure)
        {
            return true;
        }
        if let C::Answer { id, question, .. } = &command
            && self.assignment_answer_failed(thread, *id, *question, &failure)
        {
            return true;
        }
        if self.failed_bot_save(thread, &command, &failure) {
            return true;
        }
        if self.failed_handoff(thread, &command, &failure) {
            return true;
        }
        if self.failed_managed_attention(thread, &command, &failure) {
            return true;
        }
        if self.failed_managed_request(thread, &command, &failure) {
            return true;
        }
        let Some(state) = &mut self.managed else {
            return false;
        };
        if state.thread() != thread {
            return false;
        }
        let navigation_id = |c: &C| match c {
            C::Join { id, .. }
            | C::Branch { id, .. }
            | C::Stop { id, .. }
            | C::AddParticipant { id, .. } => Some(*id),
            _ => None,
        };
        if navigation_id(&command).is_some()
            && state.navigation.pending.as_ref().and_then(navigation_id) == navigation_id(&command)
        {
            if failure.retryable
                || matches!(
                    failure.code.as_str(),
                    "ai_unavailable"
                        | "gateway_unavailable"
                        | "engine_unavailable"
                        | "storage_unavailable"
                        | "invalid_response"
                )
            {
                state.navigation.retry = Some(Instant::now() + Duration::from_secs(2));
            } else {
                state.navigation.pending = None;
                state.navigation.retry = None;
                self.messages_dirty = true;
            }
        }
        if matches!(command, C::History { .. }) {
            state.history_pending = false;
            state.history_anchor = None;
        }
        if let C::Send { id, .. } = command {
            if !matches!(&state.pending_send, Some(C::Send { id: pending, .. }) if *pending == id) {
                return false;
            }
            if failure.retryable
                || matches!(
                    failure.code.as_str(),
                    "ai_unavailable"
                        | "gateway_unavailable"
                        | "engine_unavailable"
                        | "storage_unavailable"
                        | "invalid_response"
                )
            {
                // Preserve the exact id AND payload across an uncertain reply.
                state.retry_send = true;
                state.retry_at = Instant::now() + Duration::from_secs(2);
            } else {
                state.pending_send = None;
                state.retry_send = false;
                self.give_back_sent(Some(&failure));
            }
        }
        self.waiting = false;
        self.status = Some(match failure.code.as_str() {
            "needs_lead" => koru_i18n::t(self.lang, koru_i18n::Key::RoomChatNeedsLead).into(),
            "queue_full" => koru_i18n::t(self.lang, koru_i18n::Key::RoomChatQueueFull).into(),
            _ => self.failure_words(&failure),
        });
        true
    }

    pub(crate) fn maintain_managed(&mut self, now: Instant) -> bool {
        self.retry_review_read(now);
        self.maintain_managed_attention(now);
        self.maintain_managed_requests(now);
        let Some(reader) = &self.reader else {
            return false;
        };
        let Some(state) = &mut self.managed else {
            return false;
        };
        if let Some(handoff) = state.handoff.as_mut()
            && handoff.resend_at.is_some_and(|at| now >= at)
            && reader
                .send(Command::Engine {
                    thread: state.snapshot.conversation.chat.id,
                    command: handoff.command.clone(),
                })
                .is_ok()
        {
            handoff.resend_at = None;
        }
        if state.navigation.retry.is_some_and(|at| now >= at)
            && let Some(command) = state.navigation.pending.clone()
        {
            if reader
                .send(Command::Engine {
                    thread: state.thread(),
                    command,
                })
                .is_ok()
            {
                state.navigation.retry = None;
            }
        }
        if !self.follow_tail
            && self.conversation_scroll <= 1.0
            && !state.history_pending
            && let Some(before) = state.before
        {
            let command = C::History {
                thread: state.thread(),
                before: Some(before),
            };
            if reader
                .send(Command::Engine {
                    thread: state.thread(),
                    command,
                })
                .is_ok()
            {
                state.history_pending = true;
                state.history_anchor = self.message_layouts.iter().find_map(|message| {
                    message
                        .id
                        .map(|id| (id, message.top - self.conversation_scroll))
                });
            }
        }
        if state.retry_send && now >= state.retry_at {
            if let Some(command) = state.pending_send.clone() {
                if reader
                    .send(Command::Engine {
                        thread: state.thread(),
                        command,
                    })
                    .is_ok()
                {
                    state.retry_send = false;
                }
                state.retry_at = now + Duration::from_secs(2);
            }
        }
        if let Some(poll) = state.poll(now) {
            if reader.send(Command::EnginePoll(poll)).is_err() {
                state.settled(now);
            }
        }
        false
    }

    pub(crate) fn maintain_managed_background(&mut self, now: Instant) {
        let Some(reader) = &self.reader else {
            return;
        };
        let Some(state) = &mut self.managed else {
            return;
        };
        if let Some(poll) = state.poll_background(now) {
            if reader.send(Command::EnginePoll(poll)).is_err() {
                state.settled(now);
            }
        }
    }

    pub(crate) fn stop_managed(&mut self) -> bool {
        let Some(state) = &self.managed else {
            return false;
        };
        if state.snapshot.room.is_some() {
            let Some(target) = state.room_stop_target() else {
                return false;
            };
            let thread = state.thread();
            return self.queue_command(Command::Engine {
                thread,
                command: C::StopRoom {
                    id: uuid::Uuid::new_v4(),
                    thread,
                    target,
                },
            });
        }
        let Some(turn) = state.primary_turn() else {
            return false;
        };
        self.queue_command(Command::Engine {
            thread: state.thread(),
            command: C::Stop {
                id: uuid::Uuid::new_v4(),
                turn,
            },
        })
    }
}

/// Metadata a Bot conversation tab uses to form a short tab label and a full
/// hover tooltip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManagedTabTitle {
    pub is_main: bool,
    pub bot_name: String,
    pub participants: Vec<String>,
    pub joined: bool,
    pub thread_title: String,
    pub origin_title: Option<String>,
}

impl ChatSurface {
    /// Tab title metadata from the loaded engine conversation snapshot.
    pub fn managed_tab_title(&self) -> Option<ManagedTabTitle> {
        let state = self.managed.as_ref()?;
        let snap = &state.snapshot;
        let is_main = snap.conversation.label.purpose == koru_ai_core::bots::BotChatPurpose::Main;
        let bot_id = snap.conversation.label.bot_id.as_uuid();
        let mut participants = Vec::new();
        // Keep the tab's owning Bot first when it is among the participants.
        if let Some(own) = snap.participants.iter().find(|p| p.bot == bot_id) {
            let name = crate::bot_presentation::participant_name(own, self.lang)
                .trim()
                .to_owned();
            if !name.is_empty() {
                participants.push(name);
            }
        }
        for p in &snap.participants {
            if p.bot == bot_id {
                continue;
            }
            let name = crate::bot_presentation::participant_name(p, self.lang)
                .trim()
                .to_owned();
            if !name.is_empty() && !participants.contains(&name) {
                participants.push(name);
            }
        }
        let origin_title = snap
            .origin
            .as_ref()
            .map(|origin| origin.title.trim().to_owned())
            .filter(|title| !title.is_empty());
        Some(ManagedTabTitle {
            is_main,
            bot_name: snap.conversation.label.bot_name.trim().to_owned(),
            participants,
            joined: snap.joined,
            thread_title: snap.conversation.chat.title.trim().to_owned(),
            origin_title,
        })
    }

    pub(crate) fn append_managed_live(
        &mut self,
        messages: &mut Vec<MessageLayout>,
        old: Vec<MessageLayout>,
        width: f32,
    ) {
        if self.managed.is_none() {
            return;
        }
        if let Some(markdown) = self.pending_user.clone() {
            messages.push(self.user_card(&markdown, self.pending_user_tiles.clone(), width));
        }
        let untitled_doc = koru_i18n::t(self.lang, koru_i18n::Key::AiDocumentLinkUntitled);
        let state = self.managed.as_mut().expect("checked above");
        let mut old = old;
        for turn in &state.snapshot.turns {
            let Some(live) = state.live.get_mut(&turn.id) else {
                continue;
            };
            if live.bot != turn.bot {
                continue;
            }
            let shown = if let Some(now) = self.last_maintain_at
                && turn.state == "running"
            {
                live.pacer.sync(live.reply, 0, &live.text, now);
                live.pacer.shown(live.reply, 0, &live.text)
            } else {
                &live.text
            };
            let mut blocks = live.markdown.blocks(live.reply, 0, shown);
            let tail = live.markdown.tail_id();
            for (block_id, markdown) in &mut blocks {
                if *block_id == tail && markdown.contains("[[koru://bot/") {
                    *markdown = koru_ai_core::render_prompt_text(markdown);
                } else if *block_id != tail
                    && let std::borrow::Cow::Owned(rewritten) =
                        doc_links::rewrite_assistant_doc_links(
                            markdown,
                            &self.document_titles,
                            untitled_doc,
                            false,
                        )
                {
                    *markdown = rewritten;
                }
            }
            let cached = old
                .iter()
                .position(|m| m.id == Some(live.reply))
                .map(|i| old.swap_remove(i));
            let (laid, stats) = layout_cache::reconcile(
                &mut self.engine,
                cached.into_iter().collect(),
                vec![layout_cache::MessageInput {
                    id: live.reply,
                    role: ChatRole::Assistant,
                    state: if turn.state == "running" {
                        MessageState::Pending
                    } else {
                        MessageState::Interrupted
                    },
                    markdown: live.text.clone(),
                    working_folder: None,
                    display: shown.to_owned(),
                    links: vec![],
                    wrap_width: bot_presentation::wrap_width(ChatRole::Assistant, width, true),
                    external_sender_text: None,
                    usage_text: None,
                    sources: vec![],
                    blocks,
                    attachments: vec![],
                }],
                |engine, block, markdown, width| {
                    if block == tail {
                        live_markdown::tail_block(engine, block, markdown, width)
                    } else {
                        render_chat_block(engine, block, markdown, width)
                    }
                },
            );
            self.last_rebuild_stats += stats;
            messages.extend(laid);
        }
    }
}
