// SPDX-License-Identifier: MPL-2.0

//! Commands are built once from an exact WaitingCards address. No active
//! chat, selected Bot or current cursor is consulted by the transport.
use super::*;
use routine::Command as R;
use thread::{Answer, ApprovalDecision, Command as T, Prompt, QuestionAnswer, QuestionAnswerValue};

// As in the live chat, the engine can continue from an ordinary durable
// answer. A secret anywhere in the set requires the original live provider.
pub(super) fn answerable(q: &routine::WaitingQuestion) -> bool {
    q.provider_available
        || !matches!(&q.prompt, Prompt::Questions { questions, .. }
        if questions.iter().any(|item| item.secret))
}

fn answer(prompt: &Prompt, draft: &Draft, choice: Option<usize>) -> Option<Answer> {
    match prompt {
        Prompt::Approval { choices, .. } => {
            let i = choice?;
            let (approve, choice) = if choices.is_empty() {
                if i > 1 {
                    return None;
                }
                (i == 0, None)
            } else {
                let option = choices.get(i)?;
                (option.intent.grants(), Some(option.id.clone()))
            };
            Some(Answer::Approval {
                decision: if approve {
                    ApprovalDecision::Approve
                } else {
                    ApprovalDecision::Reject
                },
                choice,
            })
        }
        Prompt::Questions { questions, .. } => {
            let mut answers = Vec::new();
            for (i, q) in questions.iter().enumerate() {
                let value = if let Some(&index) = draft.options.get(&i) {
                    if q.secret {
                        return None;
                    }
                    QuestionAnswerValue::Option {
                        label: q.options.get(index)?.label.clone(),
                    }
                } else {
                    let text = draft.values.get(&i)?.clone();
                    if !q.takes_text() || text.trim().is_empty() {
                        return None;
                    }
                    QuestionAnswerValue::Text { text }
                };
                answers.push(QuestionAnswer {
                    question_id: q.id.clone(),
                    value,
                });
            }
            Some(Answer::Questions {
                answers: Some(answers),
            })
        }
    }
}

impl Clear {
    pub fn all(snapshot: &Snapshot, bot: Uuid) -> Option<Self> {
        let group = snapshot
            .waiting
            .as_ref()?
            .groups
            .iter()
            .find(|g| g.bot == Some(bot))?;
        if group.count.to_read == 0 {
            return None;
        }
        let boundary = match group.through_sequence {
            Some(sequence) => Boundary::Sequence(sequence),
            None => Boundary::Cards(blake3::Hash::from_hex(&group.cards_digest).ok()?),
        };
        Some(Self {
            bot,
            routine: None,
            boundary,
            count: group.count.to_read,
            pause: None,
        })
    }
    pub(super) fn request(self, opening: u64, scope: Scope, include_global: bool) -> Pending {
        let id = Uuid::new_v4();
        let bot = BotId::from_uuid(self.bot);
        let pause = self
            .pause
            .zip(self.routine)
            .map(|(revision, routine)| R::Enable {
                id: Uuid::new_v4(),
                bot,
                routine,
                revision,
                enabled: false,
            });
        Pending {
            id,
            opening,
            card: None,
            command: Write::Clear {
                clear: self,
                scope,
                include_global,
                batch: Default::default(),
                pause,
            },
            settles: false,
            read: false,
            first_done: Default::default(),
        }
    }
}

impl QueueView {
    pub(super) fn draft(&self) -> Draft {
        self.id()
            .and_then(|id| self.session.borrow().drafts.get(&id).map(|p| p.1.clone()))
            .unwrap_or_default()
    }

    fn set_draft(&mut self, draft: Draft) {
        let Some(opened) = self.current.as_ref() else {
            return;
        };
        let mut session = self.session.borrow_mut();
        if draft.has_text() || !draft.options.is_empty() {
            if let Some((_, prior)) = session.drafts.get_mut(&opened.id()) {
                *prior = draft;
            } else {
                session.drafts.insert(opened.id(), (opened.clone(), draft));
            }
        } else {
            session.drafts.remove(&opened.id());
        }
    }

    pub(super) fn input_changed(&mut self, index: usize) {
        if self.current.is_none() {
            self.search_inbox();
            return;
        }
        let mut draft = self.draft();
        draft
            .values
            .insert(index, self.inputs[index].borrow().value());
        draft.options.remove(&index);
        self.set_draft(draft);
        self.revision += 1;
    }

    pub(super) fn select(&mut self, opened: Opened) {
        self.end_composition();
        self.opening += 1;
        self.seen.insert(opened.id());
        self.inputs.clear();
        self.current = Some(opened);
        let draft = self.draft();
        let item = &self.current.as_ref().unwrap().card.item;
        let secrets = match item.question.as_ref().map(|q| &q.prompt) {
            Some(Prompt::Questions { questions, .. }) => {
                questions.iter().map(|q| q.secret).collect()
            }
            _ if matches!(self.id(), Some(CardId::Result(_))) => vec![false],
            _ => Vec::new(),
        };
        for (i, secret) in secrets.into_iter().enumerate() {
            let field = TextInput::with_text(
                &mut self.engine,
                koru_draw::theme::role::ui(),
                draft.values.get(&i).map(String::as_str).unwrap_or_default(),
            );
            self.inputs.push(Rc::new(RefCell::new(if secret {
                field.secret()
            } else {
                field
            })));
        }
        self.menu = None;
        self.focus = Some(Action::Back);
        self.scroll = 0.;
        self.reset_controls();
    }

    pub(crate) fn at_inbox_root(&self) -> bool {
        self.current.is_none() && self.history.is_none() && self.seek.is_none()
    }

    pub(crate) fn inbox_place(&self) -> Option<InboxPlace> {
        if self.menu.is_some() {
            return None;
        }
        if let Some(history) = &self.history {
            return Some(if history.calendar.is_some() {
                InboxPlace::Calendar
            } else if let Some(entry) = history.opened() {
                InboxPlace::Entry(entry.row.first.order.id)
            } else {
                InboxPlace::History
            });
        }
        if self.current.is_some() || self.seek.is_some() {
            return Some(InboxPlace::Card(
                self.filter,
                self.seek.map_or_else(|| self.id(), |s| s.start),
            ));
        }
        None
    }

    pub(crate) fn resume_inbox(&mut self, place: InboxPlace) -> bool {
        if self.menu.is_some()
            || self.pending.is_some()
            || self.current.is_some()
            || self.seek.is_some()
        {
            return false;
        }
        match place {
            InboxPlace::History => self.view_history(),
            InboxPlace::Calendar if self.history.is_none() => self.pick_inbox_date(),
            InboxPlace::Calendar => self.navigate(history::Move::Calendar),
            InboxPlace::Entry(id) => self.navigate(history::Move::Read(id)),
            InboxPlace::Card(filter, id) if self.history.is_none() => {
                self.entrance = Some((
                    id.map_or(Action::Start, Action::View),
                    self.filter,
                    self.first,
                    self.scroll,
                ));
                self.filter = filter;
                self.seen.clear();
                self.next(id);
                true
            }
            _ => false,
        }
    }

    /// Cards opened from the list stay in the same workspace tab. Handle
    /// Back here before the workspace walks to a different tab.
    pub(crate) fn back_from_inbox_card(&mut self) -> bool {
        self.entrance.is_some()
            && (self.current.is_some() || self.seek.is_some())
            && self.back_in_inbox()
    }

    pub(crate) fn back_in_inbox(&mut self) -> bool {
        if self.menu.is_some() {
            self.activate(Action::Cancel)
        } else if self.history.is_some() {
            self.activate(Action::History(history::Move::Back))
        } else if self.current.is_some() || self.seek.is_some() {
            self.activate(Action::Back)
        } else {
            false
        }
    }

    pub(super) fn back(&mut self) {
        self.end_composition();
        self.previous_cards.clear();
        if self.attached.is_some() || self.returns_to_chat() {
            self.target = Some(Target::Return);
            self.opening += 1;
        }
        let (focus, filter, first, scroll) =
            self.entrance.take().unwrap_or((Action::Start, None, 0, 0.));
        self.focus = Some(focus);
        self.transition = None;
        self.transition_toast = None;
        self.notice = None;
        self.anchor = None;
        self.current = None;
        self.inputs = vec![self.search.clone()];
        self.menu = None;
        self.seek = None;
        self.filter = filter;
        self.first = first;
        self.scroll = scroll;
        self.refresh_selection();
    }

    fn next(&mut self, start: Option<CardId>) {
        if self.attached.is_some() {
            self.back();
            return;
        }
        self.ended = false;
        self.transition = None;
        self.transition_toast = None;
        self.anchor = None;
        self.first = 0;
        self.seek = Some(Seek { start });
        self.notice = None;
        self.invalidate_read();
        if self.visible {
            self.deadline = Some(Instant::now());
        }
    }

    fn advance_after_clear(&mut self, clear: Clear) {
        // A clear can finish after Back, or while reviewing an unrelated
        // question. Only advance the pass that included these results.
        if self.attached.is_some() || self.history.is_some() {
            return;
        }
        if let Some(opened) = &self.current {
            let a = opened.card.address;
            if !a.order.to_read
                || a.bot != Some(clear.bot)
                || clear.routine.is_some_and(|id| a.routine != Some(id))
            {
                return;
            }
            self.settled(opened.id());
            // The next read can take a round trip to the Pod. Retire the
            // cleared card now so it cannot offer "Already answered" or Next.
            self.current = None;
            self.inputs.clear();
        } else if self.root != Some(clear.bot) && self.filter != Some(Filter::ListedBot(clear.bot))
        {
            return;
        }
        // Finish any remaining work for this Bot first. The normal end
        // of a filtered pass then picks the next card or returns to All.
        if clear.routine.is_none() {
            self.root = None;
            self.filter = Some(Filter::ListedBot(clear.bot));
            self.entrance = None;
        }
        self.rows = None;
        self.next(None);
    }

    pub(super) fn request_action(&self, action: Action) -> Option<Pending> {
        let opened = self.current.as_ref()?;
        if opened.settled
            || self.problem.is_some()
            || self.session.borrow().retries.contains_key(&self.id())
            || self.seek.is_some()
        {
            return None;
        }
        let address = opened.card.address;
        let item = &opened.card.item;
        let id = Uuid::new_v4();
        let bot = address.bot.map(BotId::from_uuid);
        let thread = ChatId::from_uuid(address.thread);
        let draft = self.draft();
        let command = match (opened.id(), action) {
            (
                _,
                Action::SetEnabled {
                    routine,
                    revision,
                    enabled,
                },
            ) if self.menu.is_none()
                && self.pending.is_none()
                && address.routine == Some(routine) =>
            {
                let bot = bot?;
                self.catalog.iter().find(|r| {
                    !r.deleted
                        && r.bot == bot.as_uuid()
                        && r.share.routine == routine
                        && r.share.revision == revision
                        && r.share.enabled != enabled
                })?;
                Write::Routine(R::Enable {
                    id,
                    bot,
                    routine,
                    revision,
                    enabled,
                })
            }
            (CardId::Question(question), Action::Decide(_) | Action::Reply) => {
                let q = item.question.as_ref()?;
                if q.id != question || q.thread != thread || !answerable(q) {
                    return None;
                }
                let choice = if let Action::Decide(i) = action {
                    Some(i)
                } else {
                    None
                };
                Write::Thread(T::Answer {
                    id,
                    question,
                    answer: answer(&q.prompt, &draft, choice)?,
                })
            }
            (CardId::FailedStart { turn, generation }, Action::RetryStart | Action::Stop) => {
                let f = item.failed_start.as_ref()?;
                if f.turn != turn || f.generation != generation || f.thread != thread {
                    return None;
                }
                Write::Thread(if action == Action::Stop {
                    T::Stop {
                        id,
                        turn: thread::Turn {
                            id: turn,
                            generation,
                            worker: f.worker.unwrap_or_default(),
                            session: f.session.unwrap_or_default(),
                        },
                    }
                } else {
                    T::Retry {
                        id,
                        thread,
                        turn,
                        expected_generation: Some(generation),
                        fresh: false,
                    }
                })
            }
            (
                CardId::Pause {
                    target,
                    thread: room,
                },
                Action::Continue | Action::Stop,
            ) if room == address.thread => Write::Thread(if action == Action::Continue {
                T::ContinueRoom { id, thread, target }
            } else {
                T::StopRoom { id, thread, target }
            }),
            (CardId::Result(occurrence), _) if occurrence == item.occurrence => {
                let bot = bot?;
                match action {
                    Action::Done => Write::Routine(R::SkipReview {
                        id,
                        bot,
                        occurrence,
                        done: true,
                    }),
                    Action::Save => Write::ThenDone {
                        first: R::SaveReview {
                            id,
                            bot,
                            occurrence,
                            from_card: true,
                            document: Uuid::new_v4(),
                            title: item.name.clone(),
                        },
                        done: R::SkipReview {
                            id: Uuid::new_v4(),
                            bot,
                            occurrence,
                            done: true,
                        },
                    },
                    Action::Run if item.revision > 0 => Write::ThenDone {
                        first: R::RunNow {
                            id,
                            bot,
                            routine: item.routine,
                            revision: item.revision,
                        },
                        done: R::SkipReview {
                            id: Uuid::new_v4(),
                            bot,
                            occurrence,
                            done: true,
                        },
                    },
                    Action::Reply | Action::Decide(_) => {
                        let typed = draft
                            .values
                            .get(&0)
                            .map(String::as_str)
                            .filter(|s| !s.trim().is_empty());
                        let body = if let Action::Decide(i) = action {
                            let card = item.shown_card.as_ref()?;
                            card.reply(card.actions.get(i)?, typed)
                        } else {
                            typed?.to_owned()
                        };
                        let main = self
                            .snapshot
                            .as_ref()?
                            .bots
                            .iter()
                            .find(|b| b.id == bot)?
                            .main_chat;
                        Write::Thread(T::Send {
                            id,
                            bot,
                            thread: main,
                            body,
                            in_reply_to: Some(item.card),
                            workspace: None,
                            from_card: Some(CardSource {
                                workspace: self.scope.workspace,
                                occurrence,
                            }),
                            mentions: vec![],
                            attachments: vec![],
                            references: vec![],
                        })
                    }
                    _ => return None,
                }
            }
            _ => return None,
        };
        Some(Pending {
            id,
            command,
            opening: self.opening,
            card: Some(opened.id()),
            settles: !matches!(action, Action::SetEnabled { .. }),
            read: matches!(opened.id(), CardId::Result(_)),
            first_done: Default::default(),
        })
    }

    fn submit(&mut self, pending: Pending) -> bool {
        if self.problem.is_some() || self.pending.is_some() {
            return false;
        }
        if !self.send(Job::Write(self.scope, pending.clone())) {
            self.fail(Fault::Problem(Problem::Offline));
            return true;
        }
        self.session
            .borrow_mut()
            .retries
            .insert(pending.card, pending.clone());
        tracing::info!(target:"koru_bots::queue",request=?pending.id,card=?pending.card,"submitted queue action");
        self.pending = Some(pending);
        if self.visible {
            self.deadline = Some(Instant::now());
        }
        self.notice = None;
        if self.menu.is_some() {
            self.dismiss_menu();
        }
        self.reset_controls();
        true
    }

    pub(super) fn submit_clear(&mut self, clear: Clear) -> bool {
        let include_global = self.stamp().is_some_and(|s| s.membership.is_some());
        self.submit(clear.request(self.opening, self.scope, include_global))
    }

    pub(super) fn receipt(&mut self, scope: Scope, pending: Pending, result: Result<(), Fault>) {
        if self.pending.as_ref().is_none_or(|p| p.id != pending.id) {
            return;
        }
        self.pending = None;
        let same = scope == self.scope
            && pending.opening == self.opening
            && (pending.card.is_none() || pending.card == self.id())
            && self.seek.is_none()
            && self.menu.is_none();
        tracing::info!(target:"koru_bots::queue",request=?pending.id,card=?pending.card,confirmed=result.is_ok(),"received queue action result");
        let session = self.sessions.get(scope);
        if !matches!(result, Err(Fault::Problem(Problem::Offline))) {
            session.borrow_mut().retries.remove(&pending.card);
        }
        let schedule = matches!(pending.command, Write::Routine(R::Enable { .. }));
        match result {
            Ok(()) if schedule => {
                // Keep the result, draft and scroll. Read the new schedule
                // from the queue, even for a replayed receipt.
                if same {
                    self.invalidate_read();
                }
            }
            Err(Fault::Stale) if schedule && same => self.notice = Some(Key::BotsRoutineErrChanged),
            Err(Fault::Refused) if schedule && same => self.notice = Some(Key::BotsRoutineErrOther),
            Ok(()) => {
                if let Some(id) = pending.card.filter(|_| pending.settles) {
                    let mut s = session.borrow_mut();
                    if pending.read {
                        s.read += 1;
                    } else {
                        s.answered += 1;
                    }
                    if matches!(
                        pending.command,
                        Write::Thread(
                            thread::Command::Send { .. } | thread::Command::Answer { .. }
                        )
                    ) {
                        s.drafts.remove(&id);
                    } else if let Some((opened, _)) = s.drafts.get_mut(&id) {
                        opened.settled = true;
                    }
                    drop(s);
                    if same {
                        self.settled(id);
                        self.next(None);
                        if matches!(
                            pending.command,
                            Write::ThenDone {
                                first: R::RunNow { .. },
                                ..
                            }
                        ) {
                            self.notice = Some(Key::QueueStarted);
                        }
                    }
                } else if same {
                    if let Write::Clear { clear, .. } = &pending.command {
                        self.advance_after_clear(*clear);
                    }
                    self.notice = Some(if pending.card.is_some() {
                        Key::QueueStarted
                    } else {
                        Key::QueueCleared
                    });
                }
            }
            Err(Fault::Already) => {
                if scope == self.scope
                    && let Some(id) = pending.card
                {
                    self.settled(id);
                }
                if same {
                    self.notice = Some(Key::QueueAlready);
                }
            }
            Err(error) if same => self.fail(error),
            Err(_) => {}
        }
        if scope == self.scope {
            self.refresh();
        }
    }

    // The pager can reach any result in a group, while the list only stores its first.
    pub(super) fn menu_address(&self, id: CardId) -> Option<Address> {
        self.current
            .as_ref()
            .filter(|c| c.id() == id)
            .map(|c| c.card.address)
            .or_else(|| {
                self.rows
                    .as_ref()?
                    .rows
                    .iter()
                    .find(|r| r.first.order.id == id)
                    .map(|r| r.first)
            })
    }

    pub(super) fn dismiss_menu(&mut self) {
        self.menu = None;
        self.frozen = None;
        self.focus = self.return_to.take();
        self.scroll = self.menu_scroll;
    }

    fn menu(&mut self, menu: Menu) {
        self.menu_pointer = None;
        if self.menu.is_none() {
            self.return_to = self.focus;
            self.menu_scroll = self.scroll;
        }
        self.opening += 1;
        match menu {
            Menu::Row(id) => {
                self.frozen = None;
                if let Some(bot) = self.menu_address(id).and_then(|r| r.bot) {
                    self.freeze(bot);
                }
            }
            Menu::Bot(id) => {
                self.frozen = None;
                if self.root == Some(id)
                    || self
                        .snapshot
                        .as_ref()
                        .and_then(|s| s.waiting.as_ref())
                        .is_some_and(|r| r.next.is_none())
                {
                    self.freeze(id);
                } else {
                    self.invalidate_read();
                }
            }
            _ => {}
        }
        self.menu = Some(menu);
        self.scroll = 0.;
        self.drag = None;
        self.focus = matches!(menu, Menu::Confirm(_)).then_some(Action::Cancel);
        self.reset_controls();
    }

    pub(super) fn activate(&mut self, action: Action) -> bool {
        if self.advancing_frame.is_some() && !matches!(action, Action::Back | Action::Cancel) {
            return false;
        }
        if self.history.is_some() {
            match action {
                Action::History(m)
                    if self.problem.is_none() || matches!(m, history::Move::Back) =>
                {
                    return self.navigate(m);
                }
                Action::Reload => {}
                _ => return false,
            }
        }
        if self.problem.is_some()
            && !matches!(
                action,
                Action::Reload | Action::Back | Action::Cancel | Action::Copy | Action::Discard
            )
        {
            return false;
        }
        match action {
            Action::Conversation(id) => return self.open_directory_row(id),
            Action::MoreThreads => return self.more_threads(),
            Action::Return => self.target = Some(Target::Return),
            Action::ViewHistory => return self.pick_inbox_date(),
            Action::RunDetails if self.current.as_ref().is_some_and(|c| c.run.is_some()) => {
                self.menu(Menu::RunDetails);
            }
            Action::View(id) => {
                let Some(row) = self
                    .rows
                    .as_ref()
                    .and_then(|r| r.rows.iter().find(|r| r.first.order.id == id))
                else {
                    return false;
                };
                self.entrance = Some((action, self.filter, self.first, self.scroll));
                self.filter = match self.root {
                    Some(bot) => Some(
                        row.first
                            .routine
                            .map(Filter::Routine)
                            .unwrap_or(Filter::Chats(bot)),
                    ),
                    None if row.first.room => Some(Filter::Room(row.first.thread)),
                    None => row.first.bot.map(Filter::ListedBot),
                };
                self.previous_cards.clear();
                self.seen.clear();
                self.next(Some(id));
            }
            Action::Draft(id) => {
                self.previous_cards.clear();
                let draft = self.session.borrow().drafts.get(&id).map(|p| p.0.clone());
                let Some(opened) = draft else { return false };
                self.entrance = Some((action, self.filter, self.first, self.scroll));
                self.select(opened);
            }
            Action::Start => {
                self.previous_cards.clear();
                self.entrance = Some((action, self.filter, self.first, self.scroll));
                self.seen.clear();
                self.next(None);
            }
            Action::PreviousCard | Action::NextCard
                if self.seek.is_some() || self.pending.is_some() =>
            {
                return false;
            }
            Action::PreviousCard => {
                if self.current.is_none() {
                    return false;
                }
                let Some(id) = self.previous_cards.pop() else {
                    return false;
                };
                if let Some(current) = self.id() {
                    self.seen.remove(&current);
                }
                self.seen.remove(&id);
                self.next(Some(id));
            }
            Action::NextCard | Action::Next => {
                if let Some(card) = self.current.as_ref().filter(|o| !o.settled) {
                    self.previous_cards.push(card.id());
                }
                self.next(None);
            }
            Action::Back => self.back(),
            Action::ClearSearch => {
                if self.current.is_some()
                    || self.root.is_some()
                    || self.search.borrow().raw_text().is_empty()
                {
                    return false;
                }
                self.reset_search();
                self.search_inbox();
                self.focus = Some(Action::Input(0));
            }
            Action::Input(i) => self.focus = Some(Action::Input(i)),
            Action::Option(i, n) => {
                let mut draft = self.draft();
                draft.options.insert(i, n);
                self.set_draft(draft);
                self.reset_controls();
            }
            Action::UseDraft => {
                let Some(draft) = self
                    .current
                    .as_ref()
                    .and_then(|c| c.card.item.shown_card.as_ref())
                    .and_then(|card| card.draft.as_ref())
                    .filter(|draft| draft.editable)
                else {
                    return false;
                };
                self.inputs[0]
                    .borrow_mut()
                    .set_text(&mut self.engine, &draft.text);
                self.input_changed(0);
                self.focus = Some(Action::Input(0));
            }
            Action::OpenThread => {
                let Some(address) = self.current.as_ref().map(|c| c.card.address) else {
                    return false;
                };
                let Some(bot) = self
                    .snapshot
                    .as_ref()
                    .and_then(|s| s.bots.iter().find(|b| Some(b.id.as_uuid()) == address.bot))
                else {
                    return false;
                };
                self.target = Some(Target::Thread(
                    bot.clone().into(),
                    if self.shared_review() {
                        bot.main_chat
                    } else {
                        ChatId::from_uuid(address.thread)
                    },
                ));
            }
            Action::OpenDocument(id) => self.target = Some(Target::Document(id)),
            Action::Edit(id) | Action::Metrics(id) => {
                let Some(info) = self
                    .catalog
                    .iter()
                    .find(|r| r.share.routine == id && !r.deleted)
                else {
                    return false;
                };
                self.target = Some(if action == Action::Edit(id) {
                    Target::Edit(BotId::from_uuid(info.bot), id)
                } else {
                    Target::Metrics(id)
                });
                if self.menu.is_some() {
                    self.activate(Action::Cancel);
                }
            }
            Action::Clear(clear) => {
                if clear.pause.is_none()
                    && koru_ai_ui::skips_result_clear_confirmation(self.scope.profile)
                {
                    return self.submit_clear(clear);
                }
                self.remember_clear = false;
                self.menu(Menu::Confirm(clear));
            }
            Action::RememberClear => {
                if !matches!(self.menu, Some(Menu::Confirm(Clear { pause: None, .. }))) {
                    return false;
                }
                self.remember_clear = !self.remember_clear;
                self.reset_controls();
            }
            Action::Confirm => {
                let Some(Menu::Confirm(clear)) = self.menu else {
                    return false;
                };
                let remember = self.remember_clear && clear.pause.is_none();
                let submitted = self.submit_clear(clear);
                if submitted && remember && self.pending.is_some() {
                    koru_ai_ui::remember_result_clear_confirmation(self.scope.profile);
                }
                return submitted;
            }
            Action::Retry(expected) => {
                let pending = {
                    let s = self.session.borrow();
                    s.retries
                        .get(&self.id())
                        .or_else(|| s.retries.get(&None))
                        .cloned()
                };
                let Some(mut pending) = pending else {
                    return false;
                };
                if pending.id != expected {
                    return false;
                }
                pending.opening = self.opening;
                return self.submit(pending);
            }
            Action::CopyResult => {
                let Some(opened) = self.current.as_ref() else {
                    return false;
                };
                let id = opened.id();
                if self.copying.is_some() || !matches!(id, CardId::Result(_)) || opened.settled {
                    return false;
                }
                if !self.send(Job::Copy(self.scope, None, opened.text.clone())) {
                    return false;
                }
                self.copying = Some(id);
            }
            Action::Copy | Action::Discard => {
                let Some(id) = self.id() else { return false };
                if action == Action::Copy {
                    if !self.send(Job::Copy(self.scope, Some(id), self.draft().text())) {
                        return false;
                    }
                    self.copying = Some(id);
                } else {
                    self.session.borrow_mut().drafts.remove(&id);
                    self.session.borrow_mut().retries.remove(&Some(id));
                    self.back();
                }
            }
            Action::Menu(id) => self.menu(Menu::Bot(id)),
            Action::AddContext => self.menu(Menu::Context),
            Action::InsertPath(kind) if self.menu == Some(Menu::Context) => {
                self.activate(Action::Cancel);
                self.path_request = Some(kind);
                self.focus = Some(Action::Input(0));
            }
            Action::Dictate => {
                self.wants_voice = true;
                self.focus = Some(Action::Input(0));
            }
            Action::More(id) => self.menu(Menu::Row(id)),
            Action::Overflow => self.menu(Menu::Chips),
            Action::Cancel => {
                self.dismiss_menu();
                self.reset_controls();
            }
            Action::Filter(filter) => {
                self.end_composition();
                let through = matches!(self.menu, Some(Menu::Bot(_))) || self.current.is_some();
                // Narrow an Inbox pass without changing the entry point.
                // Back and the chip row still belong to the workspace.
                let filter = match (self.root, self.menu, filter) {
                    (None, Some(Menu::Bot(bot)), None) => Some(Filter::ListedBot(bot)),
                    _ if !through && self.filter == filter => None,
                    _ => filter,
                };
                if self.current.is_some() && matches!(self.menu, Some(Menu::Bot(_))) {
                    if self.filter == filter {
                        return self.activate(Action::Cancel);
                    }
                    // Retire the popup, then reuse the ordinary next-card
                    // transition so no loading page flashes between results.
                    self.frame = self.menu_underlay.take();
                }
                self.previous_cards.clear();
                if !through {
                    self.entrance = None;
                }
                self.filter = filter;
                self.menu = None;
                self.frozen = None;
                self.transition = None;
                self.transition_toast = None;
                self.notice = None;
                self.anchor = None;
                self.first = 0;
                self.scroll = 0.;
                self.size = 200;
                self.seen.clear();
                if self.current.is_none() {
                    self.inputs = vec![self.search.clone()];
                }
                self.ended = false;
                self.focus = Some(action);
                self.seek = through.then_some(Seek { start: None });
                self.refresh_selection();
            }
            Action::Earlier | Action::MoreRows => {
                self.capture_anchor();
                if action == Action::Earlier {
                    self.first = self.first.saturating_sub(200);
                } else if self.size < 600 {
                    self.size += 200;
                } else {
                    self.first += 200;
                }
                self.invalidate_read();
            }
            Action::Reload => {
                self.refresh();
                self.invalidate_read();
            }
            _ => {
                let Some(request) = self.request_action(action) else {
                    return false;
                };
                return self.submit(request);
            }
        }
        true
    }
}
