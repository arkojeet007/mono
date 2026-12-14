// SPDX-License-Identifier: MPL-2.0

//! Both entry points use the Bot's existing review queue. Blocked items
//! precede paginated Routine results on the first page. A pill selects by
//! thread there, then keeps the exact occurrence through later refreshes.
use super::*;

impl State {
    pub(crate) fn observe_revision(&mut self, boot: Uuid, revision: u64) -> bool {
        if self.revision.replace((boot, revision)) == Some((boot, revision)) {
            return false;
        }
        self.stamp = None;
        self.dirty = true;
        true
    }
}

fn thread_of(item: &wire::ReviewItem) -> Option<ChatId> {
    item.question
        .as_ref()
        .map(|q| q.thread)
        .or_else(|| item.failed_start.as_ref().map(|f| f.thread))
        .or_else(|| {
            item.room_hop_pause
                .as_ref()
                .map(|pause| ChatId::from_uuid(pause.thread))
        })
}

impl ChatSurface {
    pub(super) fn review_failure(&self, failure: &koru_ai_wire::Failure) -> String {
        match failure.code.as_str() {
            "forbidden" | "wrong_owner" | "not_allowed" | "unauthenticated" => {
                t(self.lang, Words::AssignDenied).to_owned()
            }
            _ => self.failure_words(failure),
        }
    }

    /// May be armed before the reader has delivered this thread's Boot.
    pub fn show_assignment_attention(&mut self, thread: ChatId) {
        if self.review.assignment == Some(thread)
            || self.owned.as_ref().is_some_and(|o| o.chat != thread)
        {
            return;
        }
        self.review = State {
            assignment: Some(thread),
            open: true,
            seek: true,
            token: Uuid::new_v4(),
            ..Default::default()
        };
        self.open_with_keys_in_composer();
        self.refresh_reviews();
    }

    pub fn assignment_attention_open(&self) -> bool {
        self.review.assignment.is_some() && self.review.open
    }

    /// The explicit follow-up gesture always hands the keys back to the
    /// composer, including when reusing a pane with keyboard review focus.
    pub fn focus_assignment_composer(&mut self) {
        self.dismiss_assignment_attention();
        self.open_with_keys_in_composer();
    }

    pub fn dismiss_assignment_attention(&mut self) -> bool {
        if !self.assignment_attention_open() {
            return false;
        }
        self.open_with_keys_in_composer();
        self.close_review()
    }

    pub(super) fn review_back_label(&self) -> &'static str {
        t(
            self.lang,
            if self.review.assignment.is_some() {
                Words::BotsReviewBackToThread
            } else {
                Words::BotsReviewBackToChat
            },
        )
    }

    pub(super) fn assignment_item(&self) -> bool {
        self.review_displayed()
            .is_some_and(|d| d.item.assignment_origin.is_some() || d.item.room_hop_pause.is_some())
    }

    pub(super) fn sync_assignment_card(&mut self, bot: BotId) -> bool {
        if self.review.seek {
            self.review.seek = false;
            let occurrence = self
                .review
                .items
                .iter()
                .find(|item| {
                    (item.assignment_origin.is_some() || item.room_hop_pause.is_some())
                        && thread_of(item) == self.review.assignment
                })
                .map(|item| item.occurrence);
            return match occurrence {
                Some(id) => self.open_routine_result(bot, id),
                // The item can have settled between the click and queue read.
                None => self.close_review(),
            };
        }
        if !self.review.open || !self.assignment_item() || !self.review_selected_pending() {
            return false;
        }
        let Some(selected) = self.review.selected.as_ref() else {
            return false;
        };
        let Some(item) = self.review.items.iter().find(|item| {
            item.occurrence == selected.item.occurrence
                && thread_of(item) == thread_of(&selected.item)
        }) else {
            // Settled elsewhere. Never move the person's keyboard onto a
            // different unanswered question in place of the retired one.
            return self.close_review();
        };
        if item.question != selected.item.question
            || item.failed_start != selected.item.failed_start
            || item.room_hop_pause != selected.item.room_hop_pause
        {
            self.open_routine_result(bot, item.occurrence);
        }
        true
    }

    /// An assignment decision stays visible and disabled until its receipt.
    /// Main chat also receives receipts for the child conversation here.
    pub(crate) fn assignment_answered(
        &mut self,
        thread: ChatId,
        request: Uuid,
        question: Uuid,
    ) -> bool {
        if self.review.answer != Some((thread, request, question)) {
            return false;
        }
        self.review.answer = None;
        self.waiting = self.attempt.is_some();
        let pane = self.assignment_attention_open();
        if self.review_question().is_some_and(|q| q.id == question)
            || self
                .room_pause()
                .is_some_and(|pause| pause.target == question)
        {
            if pane {
                self.dismiss_assignment_attention();
            } else {
                self.finish_waiting_item(question, "answered");
            }
        }
        if let Some(state) = &mut self.managed {
            state.request_full_refresh(Instant::now());
        }
        self.review.stamp = None;
        self.refresh_reviews();
        self.note_activity();
        true
    }

    pub(crate) fn assignment_answer_failed(
        &mut self,
        thread: ChatId,
        request: Uuid,
        question: Uuid,
        failure: &koru_ai_wire::Failure,
    ) -> bool {
        if self.review.answer != Some((thread, request, question)) {
            return false;
        }
        self.review.answer = None;
        self.waiting = self.attempt.is_some();
        self.status = Some(self.review_failure(failure));
        // A conflict can mean a second surface answered first. Read the
        // owner again, never retry the decision automatically.
        self.review.stamp = None;
        self.refresh_reviews();
        true
    }
}
