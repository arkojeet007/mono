// SPDX-License-Identifier: MPL-2.0

//! **A Bot tab's lifecycle** (Bots P1.8 S14), driven through the tab with
//! fake owner replies: nothing is sent before the window's confirmation;
//! progress, parked, Continue and Cancel; the tab after Archive, Unarchive,
//! Trash and Restore; one conversation's Trash; the keyboard's return.

use super::*;
use crate::bots::lifecycle::Ask;
use koru_ai_core::bots::{
    BotChatPurpose, BotLifecycleKind, BotLifecycleProgress, BotLifecycleRefusal, BotLifecycleStage,
};

fn progress(
    bot: &Bot,
    request: BotRequestId,
    kind: BotLifecycleKind,
    stage: BotLifecycleStage,
) -> Result<BotResponse, Failure> {
    Ok(BotResponse::Lifecycle {
        operation: BotLifecycleProgress {
            request_id: request,
            bot_id: bot.id,
            kind,
            chat_id: None,
            source_request_id: None,
            stage,
            refusal: (stage == BotLifecycleStage::Incomplete)
                .then_some(BotLifecycleRefusal::WorkRunning),
            members: Vec::new(),
            left_in_place: Vec::new(),
            routines_needing_access: Vec::new(),
            routines_still_on: Vec::new(),
        },
    })
}

/// Nothing at all with the link.
fn nothing_sent(f: &Fixture) {
    let sent: Vec<_> = f
        .commands
        .try_iter()
        .filter(|command| !matches!(command, Command::ListChats { .. }))
        .collect();
    assert!(sent.is_empty(), "nothing was sent");
}

/// **The navigator owns Archive and Move to Trash.** The removed chat
/// header cannot open another menu or send a command. Each confirmation says what
/// will happen in the person's words — running work stopped, a session they
/// took over included; for Trash, the conversations go and the role page,
/// results and folder stay.
#[test]
fn the_menu_and_its_questions_send_nothing_and_say_what_will_happen() {
    let mut f = listed(&[]);
    assert_eq!(f.view.lifecycle_rows(), [Ask::Archive, Ask::Trash]);
    assert!(!f.keys().contains(&actions::ACTIONS_BUTTON));
    assert!(
        !f.view.perform(region::Act::Actions),
        "the removed chat-header menu cannot open; the navigator owns it"
    );
    assert!(f.view.take_actions_request().is_none());
    let running = crate::bots::stops::WorkNow::Running;
    let (title, body, verb) = f.view.confirm_words(Ask::Archive, running).unwrap();
    assert_eq!(title, "Archive “Scout”?");
    assert!(
        body.contains("including a session you have taken over"),
        "{body}"
    );
    assert_eq!(verb, "Archive");
    let (title, body, verb) = f.view.confirm_words(Ask::Trash, running).unwrap();
    assert_eq!(title, "Move “Scout” to Trash?");
    assert!(body.contains("including a session you have taken over"));
    assert!(body.contains("conversations go to the Trash with it"));
    assert!(
        body.contains("role page, results and working folder stay where they are"),
        "never that the role page goes to Trash: {body}"
    );
    assert!(!body.contains("role page goes"), "{body}");
    assert_eq!(verb, "Move to Trash");
    nothing_sent(&f);
    // Every language has its own words for each.
    for lang in Lang::ALL {
        for key in [
            Words::BotsArchiveBody,
            Words::BotsTrashBody,
            Words::BotsTrashConversationBody,
            Words::BotsTrashMainBody,
            Words::BotsArchiveBodyIdle,
            Words::BotsArchiveBodyUnknown,
            Words::BotsTrashBodyIdle,
            Words::BotsTrashBodyUnknown,
            Words::BotsTrashMainBodyUnknown,
            Words::BotsTrashConversationBodyUnknown,
            Words::BotsSettling,
            Words::BotsLifecycleIncomplete,
            Words::BotsInTrash,
        ] {
            assert!(!t(lang, key).trim().is_empty(), "{lang:?} {key:?}");
        }
    }
}

/// **Progress is the owner's**: *Finishing the bot's current work…* while
/// it holds the Archive as moving; parked, the sentence with Continue and
/// Cancel, and only read meanwhile; Continue sends the same command by its
/// request, Cancel the Restore naming it.
#[test]
fn progress_parked_continue_and_cancel() {
    let mut f = listed(&[]);
    assert!(f.view.begin_lifecycle(Ask::Archive));
    let (request, command) = f.wrote();
    assert!(matches!(
        command,
        BotCommand::Archive { request_id, expected_revision, .. }
            if request_id == request && expected_revision == f.bot.revision
    ));
    assert!(
        f.view.lifecycle_rows().is_empty(),
        "no second ask meanwhile"
    );
    let bot = f.bot.clone();
    f.reply(
        request,
        progress(
            &bot,
            request,
            BotLifecycleKind::Archive,
            BotLifecycleStage::Captured,
        ),
    );
    assert_eq!(
        f.view.lifecycle_said().map(|said| said.words),
        Some(Words::BotsSettling)
    );
    // Read again while shown: a ReadLifecycleOperation, by its request.
    f.view.lifecycle_read_now();
    f.view.shown_pass(None);
    let (asked, read) = f.wrote();
    assert_eq!(asked, request);
    assert!(matches!(
        read,
        BotCommand::ReadLifecycleOperation { request_id, .. } if request_id == request
    ));
    f.reply(
        request,
        progress(
            &bot,
            request,
            BotLifecycleKind::Archive,
            BotLifecycleStage::Incomplete,
        ),
    );
    assert_eq!(
        f.view.lifecycle_said().map(|said| said.words),
        Some(Words::BotsLifecycleIncomplete)
    );
    let keys = f.keys();
    assert!(keys.contains(&actions::CONTINUE) && keys.contains(&actions::CANCEL_OPERATION));
    // Parked: never retried on its own — only read, on the slower clock,
    // since the owner may take it up again by itself.
    let now = std::time::Instant::now();
    let due = f.view.lifecycle_deadline(now).expect("read again later");
    assert!(
        due > now + std::time::Duration::from_secs(1),
        "the slower clock: {due:?}"
    );
    f.view.lifecycle_read_now();
    f.view.shown_pass(None);
    let writes: Vec<BotCommand> = f
        .commands
        .try_iter()
        .filter_map(|command| match command {
            Command::Write { command, .. } => Some(*command),
            _ => None,
        })
        .collect();
    assert!(
        matches!(
            writes.as_slice(),
            [BotCommand::ReadLifecycleOperation { request_id, .. }] if *request_id == request
        ),
        "a read, never the Archive again: {writes:?}"
    );
    f.reply(
        request,
        progress(
            &bot,
            request,
            BotLifecycleKind::Archive,
            BotLifecycleStage::Incomplete,
        ),
    );
    assert!(f.view.perform(region::Act::ContinueOperation));
    let (again, command) = f.wrote();
    assert_eq!(again, request);
    assert!(matches!(command, BotCommand::Archive { request_id, .. } if request_id == request));
    f.reply(
        request,
        progress(
            &bot,
            request,
            BotLifecycleKind::Archive,
            BotLifecycleStage::Incomplete,
        ),
    );
    assert!(f.view.perform(region::Act::CancelOperation));
    let (undo, command) = f.wrote();
    assert!(matches!(
        command,
        BotCommand::Restore { request_id, source_request_id, .. }
            if request_id == undo && source_request_id == request
    ));
}

/// **After Archive the tab says it is archived, its conversations stay
/// readable, and Unarchive is offered**; Unarchive brings it back paused.
#[test]
fn archive_then_unarchive_from_the_tab() {
    let mut f = listed(&[]);
    f.view.begin_lifecycle(Ask::Archive);
    let (request, _) = f.wrote();
    let bot = f.bot.clone();
    f.reply(
        request,
        progress(
            &bot,
            request,
            BotLifecycleKind::Archive,
            BotLifecycleStage::Completed,
        ),
    );
    let finished = f.view.take_lifecycle_finished();
    assert_eq!(finished.len(), 1, "the window's book is told");
    // The Bot is read again, and reads archived.
    f.view.shown_pass(None);
    let seq = f.asked();
    let mut archived = f.bot.clone();
    archived.lifecycle = BotLifecycle::Archived;
    archived.revision += 2;
    f.answer(seq, archived.id, Ok(archived.clone()));
    assert!(f.view.facts().unwrap().archived);
    f.publishable("archived");
    assert!(f.view.shows_conversation(), "its history stays readable");
    assert!(
        !f.keys().contains(&ARCHIVED),
        "identity stays in the navigator"
    );
    assert!(f.keys().contains(&actions::UNARCHIVE));
    assert_eq!(f.view.lifecycle_rows(), [Ask::Unarchive, Ask::Trash]);
    assert_eq!(
        f.view.conversations.surface.row_actions(),
        koru_chats_ui::RowActions::OPEN_ONLY,
        "an archived Bot's conversations are not trashed one by one"
    );
    assert!(f.view.perform(region::Act::Unarchive));
    let (undo, command) = f.wrote();
    assert!(matches!(
        command,
        BotCommand::Restore { source_request_id, expected_revision, .. }
            if source_request_id == request && expected_revision == archived.revision
    ));
    f.reply(
        undo,
        progress(
            &archived,
            undo,
            BotLifecycleKind::Restore,
            BotLifecycleStage::Completed,
        ),
    );
    assert_eq!(
        f.view.lifecycle_said().map(|said| said.words),
        Some(Words::BotsUnarchivedPaused)
    );
    // The moment the first window run crashed on (finding 1): every line
    // the header now says publishes under its own id.
    f.publishable("unarchived from the header, before the read");
    // And once the read says the Bot is back.
    let mut back = archived.clone();
    back.lifecycle = BotLifecycle::Active;
    back.paused = true;
    back.revision += 2;
    f.view.know_bot_for_test(back);
    f.publishable("unarchived from the header, read again");
}

/// **After Trash the tab says it is in Trash with what stayed where it was,
/// shows nothing of the conversation, and offers Restore** at the revision
/// the Trash filter lists; Restore brings it back paused.
#[test]
fn trash_then_restore_from_the_tab() {
    let mut f = listed(&[]);
    f.view.begin_lifecycle(Ask::Trash);
    let (request, _) = f.wrote();
    let bot = f.bot.clone();
    f.reply(
        request,
        progress(
            &bot,
            request,
            BotLifecycleKind::Trash,
            BotLifecycleStage::Completed,
        ),
    );
    assert!(f.view.facts().unwrap().trashed);
    assert!(!f.view.shows_conversation());
    assert_eq!(
        f.view.lifecycle_said().map(|said| said.words),
        Some(Words::BotsInTrash)
    );
    assert!(t(Lang::En, Words::BotsInTrash).contains("role page, results and working folder"));
    assert!(
        !f.keys().contains(&region::SETTINGS_BUTTON),
        "a trashed Bot has no settings"
    );
    // Its revision is the Trash filter's to say.
    f.view.shown_pass(None);
    let (seq, home) = loop {
        match f.commands.try_recv().expect("the Trash filter is read") {
            Command::Lifecycle {
                seq,
                workspace,
                lifecycle: BotLifecycle::Trashed,
            } => break (seq, workspace),
            _ => continue,
        }
    };
    assert_eq!(home, f.bot.home_workspace);
    let mut trashed = f.bot.clone();
    trashed.lifecycle = BotLifecycle::Trashed;
    trashed.revision = 9;
    f.answers
        .send(Answer::Lifecycle {
            seq,
            workspace: home,
            lifecycle: BotLifecycle::Trashed,
            result: Ok(vec![trashed.clone()]),
        })
        .unwrap();
    f.view.poll();
    assert!(f.keys().contains(&actions::RESTORE));
    assert!(f.view.perform(region::Act::Restore));
    let (undo, command) = f.wrote();
    assert_eq!(
        command,
        BotCommand::Restore {
            request_id: undo,
            bot_id: f.bot.id,
            expected_revision: 9,
            source_request_id: request
        }
    );
    f.reply(
        undo,
        progress(
            &trashed,
            undo,
            BotLifecycleKind::Restore,
            BotLifecycleStage::Completed,
        ),
    );
    assert!(!f.view.facts().unwrap().trashed);
    assert_eq!(
        f.view.lifecycle_said().map(|said| said.words),
        Some(Words::BotsRestoredPaused)
    );
}

/// **One conversation's Trash**: a row's Delete asks the window, nothing is
/// sent before the answer, the row stays until the owner says it is done,
/// and the tab then moves off it to the main conversation.
#[test]
fn a_conversation_leaves_only_on_the_owners_word_and_the_tab_moves_off_it() {
    let other = ChatId::new();
    let mut f = listed(&[(other, BotChatPurpose::Additional)]);
    f.view.show_conversation(other);
    f.view.shown_pass(None);
    assert_eq!(f.view.chat_id(), other);
    f.view.conversations.surface.ask_delete(other);
    f.view.shown_pass(None);
    assert_eq!(f.view.take_conversation_trash(), Some(other));
    nothing_sent(&f);
    let (_, body, _) = f
        .view
        .conversation_trash_words(other, crate::bots::stops::WorkNow::Unknown)
        .unwrap();
    assert!(body.contains("other conversations keep running"), "{body}");
    assert!(f.view.trash_conversation(other));
    let (request, command) = f.wrote();
    assert!(matches!(
        command,
        BotCommand::TrashChat { chat_id, .. } if chat_id == other
    ));
    assert_eq!(
        f.view.lifecycle_said().map(|said| said.words),
        Some(Words::BotsTrashingConversation)
    );
    assert_eq!(f.view.conversations.listed().len(), 2, "still listed");
    let bot = f.bot.clone();
    let mut done = progress(
        &bot,
        request,
        BotLifecycleKind::TrashChat,
        BotLifecycleStage::Completed,
    );
    if let Ok(BotResponse::Lifecycle { operation }) = &mut done {
        operation.chat_id = Some(other);
    }
    f.reply(request, done);
    assert_eq!(
        f.view.conversations.listed().len(),
        1,
        "left on the owner's word"
    );
    assert_eq!(f.view.chat_id(), f.bot.main_chat, "moved to the main one");
    assert!(f.view.shows_conversation());
}

/// Main remains available: no question, Delete request or stale confirmation.
#[test]
fn the_main_conversation_cannot_be_trashed() {
    let mut f = listed(&[]);
    let main = f.bot.main_chat;
    assert!(
        f.view
            .conversation_trash_words(main, crate::bots::stops::WorkNow::Unknown)
            .is_none()
    );
    assert!(!f.view.trash_conversation(main));
    f.view.conversations.surface.ask_delete(main);
    f.view.shown_pass(None);
    assert_eq!(f.view.take_conversation_trash(), None);
    assert!(f.view.shows_conversation());
    nothing_sent(&f);
}

/// **A second conversation's Trash waits** while one is on its way: said in
/// words, never queued.
#[test]
fn a_second_conversation_trash_waits_in_words() {
    let other = ChatId::new();
    let second = ChatId::new();
    let mut f = listed(&[
        (other, BotChatPurpose::Additional),
        (second, BotChatPurpose::Additional),
    ]);
    assert!(f.view.trash_conversation(other));
    f.wrote();
    f.view.conversations.surface.ask_delete(second);
    f.view.shown_pass(None);
    assert_eq!(f.view.take_conversation_trash(), None);
    assert_eq!(f.view.list_notice(), Some(Words::BotsErrPending));
    assert!(f.keys().contains(&list::TRASH_NOTICE));
    let notice = f
        .view
        .controls()
        .into_iter()
        .find(|control| control.key == list::TRASH_NOTICE)
        .expect("the retained status region publishes the refusal");
    assert_eq!(notice.role, ControlRole::Label);
    assert_eq!(notice.label, t(f.view.lang, Words::BotsErrPending));
    f.view.with_frame(|_, frame| {
        assert!(!frame.contains(list::CONVERSATIONS));
        assert!(!frame.contains(actions::ACTIONS_BUTTON));
        assert!(frame.node(HEADER).unwrap().rect.h > 0.0);
    });
}

/// **A competing operation** (`request_conflict` today,
/// `bot_lifecycle_pending` after the engine's fix) says something else is
/// still finishing, and the Bot's read then shows that operation.
#[test]
fn a_competing_operation_is_said_and_then_shown() {
    for code in ["request_conflict", "bot_lifecycle_pending", "bot_trashed"] {
        let mut f = listed(&[]);
        f.view.begin_lifecycle(Ask::Trash);
        let (request, _) = f.wrote();
        f.reply(request, Err(Failure::Refused(code.into())));
        let said = f.view.lifecycle_said().expect("said");
        assert!(said.refused, "{code}");
        let expected = if code == "bot_trashed" {
            Words::BotsErrBotTrashed
        } else {
            Words::BotsErrPending
        };
        assert_eq!(said.words, expected, "{code}");
        f.view.shown_pass(None);
        let seq = f.asked();
        let mut held = f.bot.clone();
        held.open_operation = Some(koru_ai_core::bots::BotOpenLifecycle {
            request_id: BotRequestId::mint(),
            kind: BotLifecycleKind::TrashChat,
            chat_id: Some(ChatId::new()),
            stage: BotLifecycleStage::Incomplete,
            refusal: Some(BotLifecycleRefusal::WorkRunning),
        });
        f.answer(seq, held.id, Ok(held));
        assert!(f.keys().contains(&actions::CONTINUE), "{code}");
        assert!(f.view.lifecycle_busy(), "{code}");
    }
}

/// **A hidden tab reads nothing about its operation**; shown again, it reads
/// at once.
#[test]
fn a_hidden_tab_reads_no_progress() {
    let mut f = listed(&[]);
    f.view.begin_lifecycle(Ask::Archive);
    let (request, _) = f.wrote();
    let bot = f.bot.clone();
    f.reply(
        request,
        progress(
            &bot,
            request,
            BotLifecycleKind::Archive,
            BotLifecycleStage::Settling,
        ),
    );
    f.view.hidden();
    let mut ws = koru_core::schema::WorkspaceDoc::create(koru_core::WorkspaceId::new(), "t")
        .expect("a document");
    let later = std::time::Instant::now() + std::time::Duration::from_secs(5);
    View::maintain(&mut f.view, &mut ws, later);
    assert!(
        f.commands
            .try_iter()
            .all(|command| !matches!(command, Command::Write { .. })),
        "hidden: no read"
    );
    f.view.shown_pass(None);
    let (asked, read) = f.wrote();
    assert_eq!(asked, request);
    assert!(matches!(read, BotCommand::ReadLifecycleOperation { .. }));
}

#[test]
fn lifecycle_dialog_does_not_restore_focus_to_the_removed_header_menu() {
    let mut f = listed(&[]);
    assert!(!f.view.focus_order().contains(&actions::ACTIONS_BUTTON));
    f.view.return_focus = Some(actions::ACTIONS_BUTTON);
    f.view.dialog_closed();
    assert_eq!(f.view.focus(), None);
}

/// **Between an Archive's answer and the next read the tab offers only what
/// the owner would take**: Unarchive and Move to Trash, never Archive
/// again, and no conversation's Trash — the owner refuses that for an
/// archived Bot (`bot_archived`).
#[test]
fn after_an_archive_the_menu_and_rows_are_true_before_the_read() {
    let mut f = listed(&[]);
    f.view.begin_lifecycle(Ask::Archive);
    let (request, _) = f.wrote();
    let bot = f.bot.clone();
    f.reply(
        request,
        progress(
            &bot,
            request,
            BotLifecycleKind::Archive,
            BotLifecycleStage::Completed,
        ),
    );
    // No read of the Bot has answered yet.
    assert_eq!(f.view.lifecycle_rows(), [Ask::Unarchive, Ask::Trash]);
    assert_eq!(
        f.view.conversations.surface.row_actions(),
        koru_chats_ui::RowActions::OPEN_ONLY
    );
}

/// **A Restore gives the Bot back to what it was before its Trash** —
/// archived, trashed, restored comes back archived — so between the
/// Restore's answer and the Bot's read the tab neither claims it active
/// nor offers anything the owner might refuse; the read then says which.
#[test]
fn after_a_restore_nothing_is_claimed_until_the_read_says_what_the_bot_is() {
    let mut f = listed(&[]);
    // Archived first, as the owner's read says.
    f.view.shown_pass(None);
    let mut archived = f.bot.clone();
    archived.lifecycle = BotLifecycle::Archived;
    archived.held_by = Some(koru_ai_core::bots::BotLifecycleHolder {
        request_id: BotRequestId::mint(),
        kind: BotLifecycleKind::Archive,
        completed_at_ms: 1,
    });
    f.view.lifecycle_moved_elsewhere();
    f.view.shown_pass(None);
    let seq = bot_read(&f);
    f.answer(seq, archived.id, Ok(archived.clone()));
    assert!(f.view.facts().unwrap().archived);
    // Then into the Trash, and back.
    f.view.begin_lifecycle(Ask::Trash);
    let (trash, _) = f.wrote();
    f.reply(
        trash,
        progress(
            &archived,
            trash,
            BotLifecycleKind::Trash,
            BotLifecycleStage::Completed,
        ),
    );
    let mut trashed = archived.clone();
    trashed.lifecycle = BotLifecycle::Trashed;
    f.view.take_trash_listing(Ok(vec![trashed.clone()]));
    assert!(f.view.perform(region::Act::Restore));
    let (undo, _) = f.wrote();
    f.reply(
        undo,
        progress(
            &trashed,
            undo,
            BotLifecycleKind::Restore,
            BotLifecycleStage::Completed,
        ),
    );
    let facts = f.view.facts().unwrap();
    assert!(!facts.trashed);
    assert!(facts.archived, "never claimed active before the read");
    assert!(f.view.lifecycle_rows().is_empty(), "nothing offered yet");
    assert_eq!(
        f.view.conversations.surface.row_actions(),
        koru_chats_ui::RowActions::OPEN_ONLY
    );
    // The read says archived: what an archived Bot offers.
    f.view.shown_pass(None);
    let seq = bot_read(&f);
    f.answer(seq, archived.id, Ok(archived.clone()));
    assert!(f.view.facts().unwrap().archived);
    assert_eq!(f.view.lifecycle_rows(), [Ask::Unarchive, Ask::Trash]);
}

/// **A trashed Bot's conversation is let go** (verified: before this, the
/// tab kept its embedded chat bound and maintained behind the header, its
/// reader free to read a conversation the owner refuses as `bot_trashed`).
/// A Restore's read binds it again.
#[test]
fn a_trashed_bots_conversation_is_let_go_and_bound_again_on_restore() {
    let mut f = listed(&[]);
    assert!(f.view.conversation().is_some(), "bound while active");
    f.view.begin_lifecycle(Ask::Trash);
    let (request, _) = f.wrote();
    let bot = f.bot.clone();
    f.reply(
        request,
        progress(
            &bot,
            request,
            BotLifecycleKind::Trash,
            BotLifecycleStage::Completed,
        ),
    );
    assert!(f.view.conversation().is_none(), "nothing of it is bound");
    let mut trashed = f.bot.clone();
    trashed.lifecycle = BotLifecycle::Trashed;
    f.view.take_trash_listing(Ok(vec![trashed.clone()]));
    assert!(f.view.conversation().is_none());
    assert!(f.view.perform(region::Act::Restore));
    let (undo, _) = f.wrote();
    f.reply(
        undo,
        progress(
            &trashed,
            undo,
            BotLifecycleKind::Restore,
            BotLifecycleStage::Completed,
        ),
    );
    f.view.shown_pass(None);
    let seq = bot_read(&f);
    let active = f.bot.clone();
    f.answer(seq, active.id, Ok(active));
    assert!(f.view.conversation().is_some(), "bound again once read");
    assert_eq!(f.view.lifecycle_rows(), [Ask::Archive, Ask::Trash]);
}

/// **An Archive Koru AI does not answer** says Koru AI is not answering,
/// never *Finishing the bot's current work…*, while it is still asked
/// about.
#[test]
fn an_unanswered_archive_says_koru_ai_is_not_answering() {
    let mut f = listed(&[]);
    f.view.begin_lifecycle(Ask::Archive);
    let (request, _) = f.wrote();
    f.reply(request, Err(Failure::lost()));
    assert_eq!(
        f.view.lifecycle_said().map(|said| said.words),
        Some(Words::BotsLifecycleUnanswered)
    );
    assert!(f.view.lifecycle_busy(), "still on its way");
}

/// The read of the Bot the tab just sent, past the other reads a lifecycle
/// answer leaves owed (its Trash filter, its list).
fn bot_read(f: &Fixture) -> u64 {
    loop {
        match f.commands.try_recv().expect("the Bot is read") {
            Command::Read { seq, .. } => return seq,
            _ => continue,
        }
    }
}

/// A Bot whose conversation's Trash is parked, as the owner's `read_bot`
/// answers it (`Bot.open_operation`, the operation waiting for the person).
fn parked_conversation_trash() -> (Bot, BotRequestId) {
    let mut held = unpaused();
    let parked = BotRequestId::mint();
    held.open_operation = Some(koru_ai_core::bots::BotOpenLifecycle {
        request_id: parked,
        kind: BotLifecycleKind::TrashChat,
        chat_id: Some(ChatId::new()),
        stage: BotLifecycleStage::Incomplete,
        refusal: Some(BotLifecycleRefusal::WorkRunning),
    });
    (held, parked)
}

/// Whether the tab offers a parked operation's two answers.
fn offers_continue_and_cancel(f: &Fixture) -> bool {
    let keys = f.keys();
    keys.contains(&super::super::actions::CONTINUE)
        && keys.contains(&super::super::actions::CANCEL_OPERATION)
}

/// **A tab's first read of its Bot adopts the open operation** — the second
/// review's fault 2. A tab restored at startup, one opened from a link and
/// one opened from the roster each read the Bot once when first shown, and
/// that first read shows the parked conversation Trash with Continue and
/// Cancel and offers no Archive or Trash, which the owner would refuse.
#[test]
fn a_tabs_first_read_adopts_the_open_operation_however_it_was_opened() {
    let (held, _) = parked_conversation_trash();
    // Restored at startup (`BotView::restored`, here with the test's link).
    let f = Fixture::opened(held.clone());
    assert!(
        f.view.lifecycle_busy(),
        "restored: adopted from the first read"
    );
    assert_eq!(
        f.view.lifecycle_said().map(|said| said.words),
        Some(Words::BotsChatTrashIncomplete)
    );
    assert!(offers_continue_and_cancel(&f), "restored");
    assert!(f.view.lifecycle_rows().is_empty(), "no Archive or Trash");
    // Opened from a link, before the roster listed it.
    for opened in ["link", "roster"] {
        let mut f = fixture();
        f.bot = held.clone();
        let (link, commands, answers) = BotsLink::test_pair();
        f.view = match opened {
            "link" => BotView::labelled(held.id, held.main_chat, "Scout", None),
            _ => BotView::opened(&RosterBot::from(held.clone())),
        };
        f.view.link = Some(link);
        f.view.started_link = true;
        f.commands = commands;
        f.answers = answers;
        f.view.set_viewport(800.0, 1600.0);
        // Its first showing reads the Bot once — the roster's row carries no
        // open operation.
        f.view.shown_pass(None);
        let seq = bot_read(&f);
        f.answer(seq, held.id, Ok(held.clone()));
        assert!(f.view.lifecycle_busy(), "{opened}: adopted");
        assert!(offers_continue_and_cancel(&f), "{opened}");
        assert!(f.view.lifecycle_rows().is_empty(), "{opened}");
    }
}

/// **A settings save keeps a conversation's parked Trash** — the second
/// review's fault 3, turned round. The owner answers an `Update` with the
/// Bot it wrote (`execute_bot_command`), which leaves `open_operation` out,
/// and a conversation's Trash does not block a save (`bot_hold`): that
/// answer is a write's, so the parked Trash and its Continue and Cancel
/// stay until a read says otherwise.
#[test]
fn a_settings_save_keeps_a_conversations_parked_trash() {
    use winit::keyboard::NamedKey;
    let (held, parked) = parked_conversation_trash();
    let mut f = Fixture::opened(held.clone());
    assert!(f.view.lifecycle_busy());
    while f.view.focus() != Some(NAME_FIELD) {
        assert!(key(&mut f.view, named(NamedKey::Tab), None));
    }
    let input = f.view.name_input();
    crate::input_engine::with(|engine| input.borrow_mut().select_all(engine));
    assert!(key(
        &mut f.view,
        WinitKey::Character("Scout two".into()),
        Some("Scout two")
    ));
    assert!(key(&mut f.view, named(NamedKey::Enter), None));
    let (request, sent) = f.wrote();
    assert!(matches!(sent, BotCommand::Update { .. }));
    let mut saved = held.clone();
    saved.config.name = "Scout two".into();
    saved.revision += 1;
    saved.open_operation = None;
    f.reply(request, Ok(BotResponse::Bot { bot: saved.clone() }));
    assert_eq!(f.view.label(), "Scout two", "the save is shown");
    assert!(
        f.view.lifecycle_busy(),
        "the parked Trash is still followed"
    );
    assert_eq!(
        f.view.lifecycle_said().map(|said| said.words),
        Some(Words::BotsChatTrashIncomplete)
    );
    assert!(offers_continue_and_cancel(&f));
    // Continue sends the parked operation again, by its own request.
    assert!(f.view.continue_lifecycle());
    let (again, _) = f.wrote();
    assert_eq!(again, parked);
}

/// **A Restore's read that fails is asked again on the bounded clock**
/// while the tab is shown (the second review's item 9): until it answers,
/// nothing is offered, and a lost answer must not leave the tab offering
/// nothing for ever.
#[test]
fn a_failed_read_after_a_restore_is_asked_again_on_the_clock() {
    let mut f = listed(&[]);
    f.view.begin_lifecycle(Ask::Trash);
    let (trash, _) = f.wrote();
    let bot = f.bot.clone();
    f.reply(
        trash,
        progress(
            &bot,
            trash,
            BotLifecycleKind::Trash,
            BotLifecycleStage::Completed,
        ),
    );
    let mut trashed = f.bot.clone();
    trashed.lifecycle = BotLifecycle::Trashed;
    f.view.take_trash_listing(Ok(vec![trashed.clone()]));
    assert!(f.view.perform(region::Act::Restore));
    let (undo, _) = f.wrote();
    f.reply(
        undo,
        progress(
            &trashed,
            undo,
            BotLifecycleKind::Restore,
            BotLifecycleStage::Completed,
        ),
    );
    f.view.shown_pass(None);
    let seq = bot_read(&f);
    f.answer(seq, f.bot.id, Err(Failure::lost()));
    assert!(f.view.lifecycle_rows().is_empty(), "still nothing claimed");
    assert!(
        f.view.maintenance_deadline().is_some(),
        "a wake is owed for the read"
    );
    let later = std::time::Instant::now() + std::time::Duration::from_secs(3);
    assert!(f.view.bot_read_due(later), "the read is due again");
    f.view.shown_pass(None);
    let seq = bot_read(&f);
    let active = f.bot.clone();
    f.answer(seq, active.id, Ok(active));
    assert_eq!(f.view.lifecycle_rows(), [Ask::Archive, Ask::Trash]);
}

/// **The unsent draft survives a Trash and its Restore** (the second
/// review's item 7): a trashed Bot's conversation reads nothing — its
/// client stopped, the window's passes not reaching it — but the view, and
/// the words the person had typed and not sent, are kept and shown again
/// when the Restore's read binds it.
#[test]
fn an_unsent_draft_survives_a_trash_and_its_restore() {
    let mut f = listed(&[]);
    for letter in ["h", "i"] {
        assert!(key(
            &mut f.view,
            WinitKey::Character(letter.into()),
            Some(letter)
        ));
    }
    assert_eq!(
        f.view.conversation_mut().expect("bound").composer_text(),
        "hi"
    );
    // Trashed elsewhere: the Trash filter names it, and its Trash
    // (`with_lifecycle_holders`).
    let mut trashed = f.bot.clone();
    trashed.lifecycle = BotLifecycle::Trashed;
    trashed.held_by = Some(koru_ai_core::bots::BotLifecycleHolder {
        request_id: BotRequestId::mint(),
        kind: BotLifecycleKind::Trash,
        completed_at_ms: 1,
    });
    f.view.take_trash_listing(Ok(vec![trashed.clone()]));
    assert!(
        f.view.conversation().is_none(),
        "let go: nothing reaches it"
    );
    assert!(f.view.perform(region::Act::Restore));
    let (undo, _) = f.wrote();
    f.reply(
        undo,
        progress(
            &trashed,
            undo,
            BotLifecycleKind::Restore,
            BotLifecycleStage::Completed,
        ),
    );
    f.view.shown_pass(None);
    let seq = bot_read(&f);
    let active = f.bot.clone();
    f.answer(seq, active.id, Ok(active));
    assert_eq!(
        f.view
            .conversation_mut()
            .expect("bound again")
            .composer_text(),
        "hi",
        "the draft is the person's still"
    );
}

/// **A tab left in front of a parked Archive sees the owner finish it** —
/// the third review's blocker, through the tab. A tab restored after a
/// restart adopts the Archive parked for its silent owner; the owner takes
/// it up again by itself (`owner_answered_bot_lifecycle`) and completes it.
/// The tab reads it while shown, and once the owner says completed it says
/// the Bot is archived and offers Unarchive — no Continue left behind.
#[test]
fn a_tab_in_front_of_a_parked_archive_sees_the_owner_finish_it() {
    let mut held = unpaused();
    let parked = BotRequestId::mint();
    held.open_operation = Some(koru_ai_core::bots::BotOpenLifecycle {
        request_id: parked,
        kind: BotLifecycleKind::Archive,
        chat_id: None,
        stage: BotLifecycleStage::Incomplete,
        refusal: Some(BotLifecycleRefusal::OwnerUnavailable),
    });
    let mut f = Fixture::opened(held.clone());
    f.view.set_settings_open(false);
    assert!(offers_continue_and_cancel(&f));
    // Shown, its clock due: a read of the parked Archive.
    f.view.lifecycle_read_now();
    f.view.shown_pass(None);
    let (asked, read) = f.wrote();
    assert_eq!(asked, parked);
    assert!(matches!(read, BotCommand::ReadLifecycleOperation { .. }));
    f.reply(
        parked,
        progress(
            &held,
            parked,
            BotLifecycleKind::Archive,
            BotLifecycleStage::Completed,
        ),
    );
    assert!(!f.view.lifecycle_busy(), "finished");
    let keys = f.keys();
    assert!(
        !keys.contains(&actions::CONTINUE),
        "no Continue left behind"
    );
    assert!(keys.contains(&actions::UNARCHIVE), "Unarchive names it");
    assert_eq!(f.view.lifecycle_rows(), [Ask::Unarchive, Ask::Trash]);
}

/// **A parked operation says the one true sentence for why the owner parked
/// it** (the third window run: a paused, idle Bot whose execution owner did
/// not answer was told some of its *work couldn't be confirmed as
/// stopped*). The reason is the owner's (`BotOpenLifecycle::refusal` on the
/// Bot's read, `BotLifecycleProgress::refusal` on the operation's, as
/// `park_bot_lifecycle` records it): `owner_unavailable` says what runs the
/// Bot did not answer; `member_conflict` that the Bot changed under it;
/// `work_running` keeps the sentence about the work; none claims no cause.
/// The tab's published line says the same words.
#[test]
fn a_parked_operation_says_why_the_owner_parked_it() {
    for (kind, refusal, words) in [
        (
            BotLifecycleKind::Archive,
            Some(BotLifecycleRefusal::OwnerUnavailable),
            Words::BotsLifecycleIncompleteOwner,
        ),
        (
            BotLifecycleKind::Trash,
            Some(BotLifecycleRefusal::MemberConflict),
            Words::BotsLifecycleIncompleteChanged,
        ),
        (
            BotLifecycleKind::Archive,
            Some(BotLifecycleRefusal::WorkRunning),
            Words::BotsLifecycleIncomplete,
        ),
        (
            BotLifecycleKind::Archive,
            None,
            Words::BotsLifecycleIncompleteOther,
        ),
        (
            BotLifecycleKind::TrashChat,
            Some(BotLifecycleRefusal::OwnerUnavailable),
            Words::BotsChatTrashIncompleteOwner,
        ),
        (
            BotLifecycleKind::TrashChat,
            Some(BotLifecycleRefusal::RevisionChanged),
            Words::BotsChatTrashIncompleteChanged,
        ),
    ] {
        let case = format!("{kind:?} {refusal:?}");
        let mut held = unpaused();
        held.paused = true;
        let chat_id = (kind == BotLifecycleKind::TrashChat).then_some(held.main_chat);
        held.open_operation = Some(koru_ai_core::bots::BotOpenLifecycle {
            request_id: BotRequestId::mint(),
            kind,
            chat_id,
            stage: BotLifecycleStage::Incomplete,
            refusal,
        });
        let mut f = Fixture::opened(held);
        f.view.set_settings_open(false);
        assert_eq!(
            f.view.lifecycle_said().map(|said| said.words),
            Some(words),
            "{case}"
        );
        // The header's line, as the window publishes it (`header_lines`).
        let line = f
            .view
            .header_lines()
            .into_iter()
            .find(|(key, _, _)| *key == actions::LIFECYCLE_NOTICE)
            .map(|(_, _, words)| words)
            .expect("the line is published");
        assert_eq!(line, t(Lang::En, words), "{case}");
        for lang in Lang::ALL {
            assert!(!t(lang, words).trim().is_empty(), "{lang:?} {words:?}");
        }
    }
}

/// **An older Bot read drained with the Archive's answer never drops it** —
/// the third review's probe, made permanent. A Bot read sent before the
/// person confirmed Archive is answered first (the link is one thread, first
/// in first out: `BotsLink`'s `run`), then the Archive's progress, and one
/// pass drains both. Folded in the order they came, the read lands while
/// the Archive is still on its way, and the Archive is still followed.
#[test]
fn an_older_bot_read_drained_with_the_archives_answer_keeps_it() {
    let mut f = listed(&[]);
    f.view.asked = false;
    f.view.shown_pass(None);
    let seq = bot_read(&f);
    assert!(f.view.begin_lifecycle(Ask::Archive));
    let (request, _) = f.wrote();
    let bot = f.bot.clone();
    assert!(
        bot.open_operation.is_none(),
        "read taken before the Archive"
    );
    f.answers
        .send(Answer::Read {
            seq,
            bot: bot.id,
            result: Ok(bot.clone()),
        })
        .unwrap();
    f.answers
        .send(Answer::Wrote {
            bot: bot.id,
            request,
            result: progress(
                &bot,
                request,
                BotLifecycleKind::Archive,
                BotLifecycleStage::Captured,
            ),
        })
        .unwrap();
    f.view.poll();
    assert!(
        f.view.lifecycle_busy(),
        "the Archive on its way is still followed"
    );
    assert!(
        f.view.lifecycle_rows().is_empty(),
        "no Archive or Trash offered while one moves"
    );
    assert_eq!(
        f.view.lifecycle_said().map(|said| said.words),
        Some(Words::BotsSettling)
    );
}

/// **The same with Continue**: a Bot read naming the operation parked was
/// sent before the person pressed Continue; the read's answer comes first,
/// the Continue's (moving) second. In that order the read cannot put the
/// operation back to parked.
#[test]
fn an_older_bot_read_drained_with_continues_answer_does_not_park_it_again() {
    let (held, parked) = parked_conversation_trash();
    let mut f = Fixture::opened(held.clone());
    f.view.set_settings_open(false);
    f.view.asked = false;
    f.view.shown_pass(None);
    let seq = bot_read(&f);
    assert!(f.view.continue_lifecycle());
    let (again, _) = f.wrote();
    assert_eq!(again, parked);
    f.answers
        .send(Answer::Read {
            seq,
            bot: held.id,
            result: Ok(held.clone()),
        })
        .unwrap();
    f.answers
        .send(Answer::Wrote {
            bot: held.id,
            request: parked,
            result: progress(
                &held,
                parked,
                BotLifecycleKind::TrashChat,
                BotLifecycleStage::Settling,
            ),
        })
        .unwrap();
    f.view.poll();
    assert!(f.view.lifecycle_busy());
    assert!(
        !offers_continue_and_cancel(&f),
        "moving: no Continue offered again"
    );
    assert_eq!(
        f.view.lifecycle_said().map(|said| said.words),
        Some(Words::BotsTrashingConversation)
    );
}

/// A list read of the tab's Routines, answered with `count` of them.
fn routines_listed(f: &mut Fixture, count: usize) -> Vec<koru_delegate_core::ScheduleId> {
    use koru_ai_core::bots::routines::*;
    let bot = f.bot.id;
    f.view.routines.show(Some(bot), true);
    let Some(Command::ReadRoutines { seq, .. }) = f.view.routines.read() else {
        panic!("a list read is owed")
    };
    let items: Vec<BotRoutineListItem> = (0..count)
        .map(|_| BotRoutineListItem {
            importance: Default::default(),
            run: Default::default(),
            schedule_id: koru_delegate_core::ScheduleId::mint(),
            creation: BotRoutineCreationObservation {
                request_id: BotRequestId::mint(),
                state: BotRoutineCreationState::Bound,
                refusal: None,
                updated_at_ms: 0,
            },
            grant: BotRoutineGrantSummary {
                source_bot_policy_revision: 1,
                grant_revision: 1,
                access: BotAccess::Default,
                selected_page_count: 0,
            },
            live: BotRoutineLiveObservation::NotLive {},
            local_conversations: BotRoutineLocalConversations::Unavailable {},
        })
        .collect();
    let ids = items.iter().map(|item| item.schedule_id).collect();
    assert!(f.view.routines.answer(
        seq,
        bot,
        Ok(BotRoutineListPage {
            bot_id: bot,
            bot_revision: 1,
            effective_model: BotRoutineModelObservation::Unavailable {},
            items,
            next_schedule: None,
        }),
    ));
    ids
}

/// **The Archive and Trash questions say the Bot's Routines will be
/// paused**: with their number when the list was read, plainly when it was
/// not, and not at all for a Bot known to have none.
#[test]
fn routine_control_archive_and_trash_questions_say_the_routines_will_be_paused() {
    let idle = crate::bots::stops::WorkNow::Idle;
    let mut f = listed(&[]);
    for ask in [Ask::Archive, Ask::Trash] {
        let (_, body, _) = f.view.confirm_words(ask, idle).unwrap();
        assert!(
            body.ends_with("Any Routines it has will be paused."),
            "{body}"
        );
    }
    routines_listed(&mut f, 3);
    for ask in [Ask::Archive, Ask::Trash] {
        let (_, body, _) = f.view.confirm_words(ask, idle).unwrap();
        assert!(body.ends_with("Its 3 Routines will be paused."), "{body}");
    }
    let mut f = listed(&[]);
    routines_listed(&mut f, 1);
    let (_, body, _) = f.view.confirm_words(Ask::Trash, idle).unwrap();
    assert!(body.ends_with("Its Routine will be paused."), "{body}");
    let mut f = listed(&[]);
    routines_listed(&mut f, 0);
    let (_, body, _) = f.view.confirm_words(Ask::Trash, idle).unwrap();
    assert!(!body.contains("Routine"), "{body}");
    nothing_sent(&f);
}

/// **While a Trash or an Archive is pausing the Bot's Routines the tab says
/// so**, from the owner's own members: a Routine is paused only on its
/// owner's answer, and the sentence goes when none is left to hear about.
#[test]
fn routine_control_trash_says_its_routines_are_being_paused() {
    use koru_ai_core::bots::{
        BotLifecycleIntended, BotLifecycleMemberOutcome, BotLifecycleMemberStage,
        BotLifecycleSubject,
    };
    for (ask, kind) in [
        (Ask::Trash, BotLifecycleKind::Trash),
        (Ask::Archive, BotLifecycleKind::Archive),
    ] {
        let mut f = listed(&[]);
        assert!(f.view.begin_lifecycle(ask));
        let (request, _) = f.wrote();
        let bot = f.bot.clone();
        let member = |stage| BotLifecycleMemberOutcome {
            subject: BotLifecycleSubject::Routine {
                workspace_id: bot.home_workspace,
                document_id: koru_ai_core::DocumentId::new(),
            },
            intended: BotLifecycleIntended::Hide,
            stage,
            retained: None,
        };
        let moving = |members| {
            let Ok(BotResponse::Lifecycle { mut operation }) =
                progress(&bot, request, kind, BotLifecycleStage::Captured)
            else {
                unreachable!()
            };
            operation.members = members;
            Ok(BotResponse::Lifecycle { operation })
        };
        f.reply(
            request,
            moving(vec![
                member(BotLifecycleMemberStage::Acknowledged),
                member(BotLifecycleMemberStage::Pending),
            ]),
        );
        assert_eq!(
            f.view.lifecycle_said().map(|said| said.words),
            Some(Words::BotsRoutinesPausingForLifecycle)
        );
        // Every Routine answered: the rest of the operation's own sentence.
        f.view.lifecycle_read_now();
        f.view.shown_pass(None);
        let (asked, _) = f.wrote();
        assert_eq!(asked, request);
        f.reply(
            request,
            moving(vec![
                member(BotLifecycleMemberStage::Acknowledged),
                member(BotLifecycleMemberStage::Acknowledged),
            ]),
        );
        assert_eq!(
            f.view.lifecycle_said().map(|said| said.words),
            Some(Words::BotsSettling)
        );
    }
}

/// **After an Unarchive or a Restore the Routines stay paused, and the three
/// lists are the owner's**: which need their access chosen again, and which
/// may still be on. The tab says to look before the Bot is resumed, and the
/// Routines pane holds the lists.
#[test]
fn routine_control_restore_reports_routines_needing_access_and_still_on() {
    let mut f = listed(&[]);
    f.view.begin_lifecycle(Ask::Archive);
    let (request, _) = f.wrote();
    let bot = f.bot.clone();
    f.reply(
        request,
        progress(
            &bot,
            request,
            BotLifecycleKind::Archive,
            BotLifecycleStage::Completed,
        ),
    );
    let _ = f.view.take_lifecycle_finished();
    f.view.shown_pass(None);
    let seq = f.asked();
    let mut archived = f.bot.clone();
    archived.lifecycle = BotLifecycle::Archived;
    archived.revision += 2;
    f.answer(seq, archived.id, Ok(archived.clone()));
    let ids = routines_listed(&mut f, 3);
    assert!(f.view.perform(region::Act::Unarchive));
    let (undo, _) = f.wrote();
    let Ok(BotResponse::Lifecycle { mut operation }) = progress(
        &archived,
        undo,
        BotLifecycleKind::Restore,
        BotLifecycleStage::Completed,
    ) else {
        unreachable!()
    };
    operation.routines_needing_access = vec![ids[0]];
    operation.routines_still_on = vec![ids[1]];
    f.reply(undo, Ok(BotResponse::Lifecycle { operation }));
    assert_eq!(
        f.view.lifecycle_said().map(|said| said.words),
        Some(Words::BotsRestoredCheckRoutines)
    );
    let restored = f.view.routines.controls_data().restored.expect("held");
    assert_eq!(restored.needing_access, [ids[0]]);
    assert_eq!(restored.still_on, [ids[1]]);
    // The window's book carries them to the Bot's other surfaces.
    let finished = f.view.take_lifecycle_finished();
    assert_eq!(finished.last().unwrap().routines, restored);

    // A Restore that names none: paused, and nothing more to look at.
    let mut f = listed(&[]);
    f.view.begin_lifecycle(Ask::Archive);
    let (request, _) = f.wrote();
    let bot = f.bot.clone();
    f.reply(
        request,
        progress(
            &bot,
            request,
            BotLifecycleKind::Archive,
            BotLifecycleStage::Completed,
        ),
    );
    f.view.shown_pass(None);
    let seq = f.asked();
    let mut again = f.bot.clone();
    again.lifecycle = BotLifecycle::Archived;
    again.revision += 2;
    f.answer(seq, again.id, Ok(again));
    assert!(f.view.perform(region::Act::Unarchive));
    let (undo, _) = f.wrote();
    f.reply(
        undo,
        progress(
            &bot,
            undo,
            BotLifecycleKind::Restore,
            BotLifecycleStage::Completed,
        ),
    );
    assert_eq!(
        f.view.lifecycle_said().map(|said| said.words),
        Some(Words::BotsUnarchivedPaused)
    );
    let restored = f.view.routines.controls_data().restored.expect("held");
    assert!(!restored.needs_a_look());
}

#[test]
fn archived_bot_hides_conversations_button_and_keeps_unarchive() {
    let mut f = listed(&[]);

    f.view.begin_lifecycle(Ask::Archive);
    let (request, _) = f.wrote();
    let bot = f.bot.clone();
    f.reply(
        request,
        progress(
            &bot,
            request,
            BotLifecycleKind::Archive,
            BotLifecycleStage::Completed,
        ),
    );
    f.view.shown_pass(None);
    let seq = f.asked();
    let mut archived = f.bot.clone();
    archived.lifecycle = BotLifecycle::Archived;
    archived.revision += 2;
    f.answer(seq, archived.id, Ok(archived));

    let keys = f.keys();
    assert!(
        !keys.contains(&list::CONVERSATIONS_BUTTON),
        "archived Bot must hide the Conversations button"
    );
    assert!(
        keys.contains(&actions::UNARCHIVE),
        "archived Bot keeps its Unarchive button"
    );
}

#[test]
fn set_paused_pauses_and_resumes_a_single_bot_and_skips_no_ops() {
    let mut f = listed(&[]);
    assert!(
        !f.view.set_paused(false),
        "resuming an already active Bot is a no-op"
    );
    assert!(f.view.set_paused(true), "pausing an active Bot writes");
    let (pause_req, cmd) = f.wrote();
    assert!(matches!(cmd, BotCommand::Pause { .. }));
    let mut paused_bot = f.bot.clone();
    paused_bot.paused = true;
    paused_bot.revision += 1;
    f.reply(
        pause_req,
        Ok(pending(
            pause_req,
            &paused_bot,
            BotOperationKind::Pause,
            BotOperationStatus::Accepted,
        )),
    );
    f.view.know_bot_for_test(paused_bot.clone());
    assert!(
        !f.view.set_paused(true),
        "pausing an already paused Bot is a no-op"
    );
    assert!(f.view.set_paused(false), "resuming a paused Bot writes");
    let (_, resume_cmd) = f.wrote();
    assert!(matches!(resume_cmd, BotCommand::Resume { .. }));
}
