// SPDX-License-Identifier: MPL-2.0

//! The window's half of a Bot's lifecycle (S14): its menu and its question,
//! nothing sent before a yes, the keyboard's return, and the Trash's Bot
//! rows — Restore only where it can be asked for, never a permanent delete,
//! and an Empty Trash that says what it leaves.

use std::sync::mpsc::Receiver;

use koru_ai_core::bots::{Bot, BotCommand, BotId, BotLifecycleKind, BotRequestId};
use koru_i18n::{Key as Words, t};
use koru_store_core::ids::WorkspaceId;

use crate::bots::BotView;
use crate::bots::lifecycle::Ask;
use crate::bots::link::{BotsLink, Command};
use crate::mainview::MainView;
use crate::mainview::context_menu::{MenuAction, MenuSubject};
use crate::mainview::harness::*;
use crate::mainview::tab::{Tab, TabView};
use crate::mainview::trash::ConfirmSubject;

/// A window with a Bot tab in front, over a link the test holds.
fn with_bot_tab() -> (MainView, Receiver<Command>, Bot) {
    let (mut v, _w) = container();
    let bot = crate::bots::tests::bot(BotId::mint(), WorkspaceId::new(), "Scout", false);
    let (commands, _answers, _) = push_bot_tab(&mut v, &bot);
    // The answers' end stays open for the test's life.
    std::mem::forget(_answers);
    (v, commands, bot)
}

/// Push one more tab of `bot`, in front, over its own link: the commands
/// it sends, the end its answers go in by, and the tab's identity.
fn push_bot_tab(
    v: &mut MainView,
    bot: &Bot,
) -> (
    Receiver<Command>,
    std::sync::mpsc::SyncSender<crate::bots::link::Answer>,
    u64,
) {
    let (link, commands, answers) = BotsLink::test_pair();
    let mut view = BotView::with_link(bot.id, bot.main_chat, link);
    koru_workspace_host::View::set_viewport(&mut view, 800.0, 600.0);
    view.know_bot_for_test(bot.clone());
    let tab = Tab::bot(view);
    let id = tab.id;
    v.tabs_mut().push(tab);
    (commands, answers, id)
}

/// The whole window's published tree is one AccessKit can take
/// (`crate::bots::tests::assert_publishable`): the Bot tab, the roster,
/// the Trash and any question, together.
fn window_publishable(v: &mut MainView, stage: &str) {
    v.seat_accessibility(koru_workspace_host::accessibility::WindowSlot::from_raw(1));
    let tree = v.semantics(
        koru_workspace_host::accessibility::ViewSlot::from_raw(1),
        koru_workspace_host::accessibility::Scope::Whole,
    );
    crate::bots::tests::assert_publishable(stage, &tree);
}

/// The identity of the tab in front.
fn front(v: &mut MainView) -> u64 {
    v.tabs_mut().active_mut().id
}

fn writes(commands: &Receiver<Command>) -> Vec<BotCommand> {
    commands
        .try_iter()
        .filter_map(|command| match command {
            Command::Write { command, .. } => Some(*command),
            _ => None,
        })
        .collect()
}

#[test]
fn only_completed_trash_closes_the_bots_tabs_and_offers_restore() {
    let (mut v, _, other) = with_bot_tab();
    let keep = front(&mut v);
    let bot = crate::bots::tests::bot(BotId::mint(), other.home_workspace, "Test", false);
    let (_, _, first) = push_bot_tab(&mut v, &bot);
    let (commands, answers, tab) = push_bot_tab(&mut v, &bot);
    assert!(v.choose_bot_lifecycle(bot.id, tab, MenuAction::TrashBot));
    v.settle_confirm(true);
    let [
        BotCommand::Trash {
            request_id: source, ..
        },
    ] = writes(&commands)[..]
    else {
        panic!()
    };
    assert!(!v.record_bot_lifecycle());
    assert_eq!(front(&mut v), tab);
    answers
        .send(crate::bots::link::Answer::Wrote {
            bot: bot.id,
            request: source,
            result: Ok(koru_ai_core::bots::BotResponse::Lifecycle {
                operation: koru_ai_core::bots::BotLifecycleProgress {
                    request_id: source,
                    bot_id: bot.id,
                    kind: BotLifecycleKind::Trash,
                    chat_id: None,
                    source_request_id: None,
                    stage: koru_ai_core::bots::BotLifecycleStage::Completed,
                    refusal: None,
                    members: vec![],
                    left_in_place: vec![],
                    routines_needing_access: vec![],
                    routines_still_on: vec![],
                },
            }),
        })
        .unwrap();
    bot_view_by_id(&mut v, tab).shown_pass(None);
    assert!(v.record_bot_lifecycle());
    assert!(v.asking_bot_tab(first, bot.id).is_none());
    assert!(v.asking_bot_tab(tab, bot.id).is_none());
    assert!(v.asking_bot_tab(keep, other.id).is_some());
    assert!(
        matches!(v.toast.as_ref(), Some((_, crate::mainview::ToastPayload::RestoreBot {
        bot: id, source: request, ..
    })) if *id == bot.id && *request == source)
    );
}

/// **Archive from the menu asks first, in the person's words; Cancel sends
/// nothing; a yes sends the Archive from the Bot's tab.**
#[test]
fn archive_is_asked_about_and_sent_only_on_yes() {
    let (mut v, commands, bot) = with_bot_tab();
    let tab = front(&mut v);
    window_publishable(&mut v, "a Bot tab in front");
    assert!(v.choose_bot_lifecycle(bot.id, tab, MenuAction::ArchiveBot));
    window_publishable(&mut v, "the Archive question");
    let (dialog, subject) = v.confirm.as_ref().expect("it asks");
    assert_eq!(dialog.title(), "Archive “Scout”?");
    assert!(
        dialog
            .body()
            .contains("including a session you have taken over")
    );
    assert_eq!(
        *subject,
        ConfirmSubject::BotLifecycle {
            bot: bot.id,
            tab,
            ask: Ask::Archive
        }
    );
    assert!(writes(&commands).is_empty(), "nothing before the answer");
    v.settle_confirm(false);
    assert!(v.confirm.is_none());
    assert!(writes(&commands).is_empty(), "a no sends nothing");

    v.choose_bot_lifecycle(bot.id, tab, MenuAction::TrashBot);
    let (dialog, _) = v.confirm.as_ref().expect("it asks");
    assert!(
        dialog
            .body()
            .contains("role page, results and working folder stay where they are")
    );
    v.settle_confirm(true);
    let sent = writes(&commands);
    assert!(
        matches!(sent.as_slice(), [BotCommand::Trash { bot_id, .. }] if *bot_id == bot.id),
        "{sent:?}"
    );
}

/// **The menu has only the rows the tab offers**, and a conversation's
/// row dims while another operation of the Bot is on its way.
#[test]
fn the_menus_rows_are_the_tabs() {
    let (mut v, _commands, bot) = with_bot_tab();
    let tab = front(&mut v);
    let TabView::Bot(view) = &mut v.tabs_mut().active_mut().view else {
        panic!("a Bot tab");
    };
    assert_eq!(view.lifecycle_rows(), [Ask::Archive, Ask::Trash]);
    let chat = koru_ai_ui::ChatId::new();
    assert!(view.trash_conversation(chat));
    let menu = crate::mainview::context_menu::ContextMenu::new(
        &mut v.engine,
        MenuSubject::BotConversation {
            bot: bot.id,
            chat,
            tab,
        },
        (10.0, 10.0),
        vec![MenuAction::TrashBotConversation],
    );
    assert_eq!(v.enabled_items(&menu), [false], "waits, saying why");
}

/// **Archive and Move to Trash dim, not hide, while a change of the Bot is
/// still being delivered** — the owner refuses both with
/// `bot_operation_pending` until what runs the Bot takes it — and are
/// offered again once the Bot's read names nothing. The read is as `read`
/// fills it in (`bot_pending_change`,
/// `apps/koru-ai-server/src/worker/bots/admission.rs`).
#[test]
fn archive_and_trash_dim_while_a_change_is_delivered() {
    let (mut v, _commands, mut bot) = with_bot_tab();
    let tab = front(&mut v);
    let id = bot.id;
    let menu = |v: &mut MainView| {
        crate::mainview::context_menu::ContextMenu::new(
            &mut v.engine,
            MenuSubject::Bot { bot: id, tab },
            (10.0, 10.0),
            vec![MenuAction::ArchiveBot, MenuAction::TrashBot],
        )
    };
    let offered = menu(&mut v);
    assert_eq!(v.enabled_items(&offered), [true, true]);
    bot.pending_change = Some(koru_ai_core::bots::BotPendingChange {
        request_id: BotRequestId::mint(),
        kind: koru_ai_core::bots::BotOperationKind::Pause,
        since_ms: 1,
        last_answer: None,
    });
    let TabView::Bot(view) = &mut v.tabs_mut().active_mut().view else {
        panic!("a Bot tab");
    };
    view.know_bot_for_test(bot.clone());
    let held = menu(&mut v);
    assert_eq!(
        v.enabled_items(&held),
        [false, false],
        "dimmed, still listed"
    );
    bot.pending_change = None;
    let TabView::Bot(view) = &mut v.tabs_mut().active_mut().view else {
        panic!("a Bot tab");
    };
    view.know_bot_for_test(bot);
    let again = menu(&mut v);
    assert_eq!(v.enabled_items(&again), [true, true]);
}

/// **The Trash's Bot rows**: a Bot conversation the owner lists in Trash
/// is a row, restorable as the owner says. Deleting one for good asks
/// first, by its name, and Empty Trash counts it and says what a Bot takes
/// with it (2026-11-24).
#[test]
fn bot_rows_in_the_trash_restore_delete_after_asking_and_the_empty_counts_them() {
    let (mut v, mut w) = container();
    let home = WorkspaceId::new();
    v.bot_trash.set_workspace(Some(home));
    let bot = BotId::mint();
    let chat = koru_ai_ui::ChatId::new();
    v.bot_trash.listed_for_test(
        Vec::new(),
        vec![crate::bots::tests::trashed_chat(
            bot,
            "Writer",
            chat,
            "Notes",
            (BotRequestId::mint(), BotLifecycleKind::TrashChat),
            koru_ai_core::bots::BotChatRestore::Conversation,
        )],
    );
    let rows = v.bot_trash.rows();
    assert_eq!(rows.len(), 1);
    assert!(rows[0].restorable);
    // A Trash tab is given them, as it is given the bin's runs.
    let mut trash = crate::trash::TrashView::new();
    trash.set_bots(rows);
    trash.catch_up(&w.ws);
    let node = koru_core::NodeId::from_uuid(chat.as_uuid());
    let (bots, rest) = trash.split_bots(vec![node]);
    assert_eq!(bots, [crate::bots::trash::BotSubject::Chat { bot, chat }]);
    assert!(rest.is_empty());
    let mut tab = Tab::trash();
    tab.view = TabView::Trash(trash);
    v.tabs_mut().push(tab);
    window_publishable(&mut v, "the Trash with a Bot row");
    // A permanent delete of a Bot row asks first, by its name.
    v.pending_delete_forever = Some((vec![node], false));
    v.drain_trash_all(&mut w.ws);
    let (dialog, _) = v.confirm.take().expect("it asked");
    assert!(
        dialog
            .body()
            .starts_with("\u{201C}Notes\u{201D} will be removed"),
        "{}",
        dialog.body()
    );
    // Emptying the bin counts it, and says what a Bot takes with it.
    let doc = a_document(&mut w.ws, "A");
    v.pending_trash = Some((doc, false));
    v.drain_trash_all(&mut w.ws);
    v.pending_empty_trash = Some(false);
    v.drain_trash_all(&mut w.ws);
    let (dialog, _) = v.confirm.as_ref().expect("it asked");
    assert!(
        dialog.body().contains("2 items will be removed"),
        "{}",
        dialog.body()
    );
    assert!(
        dialog.body().contains("Pages it made stay"),
        "{}",
        dialog.body()
    );
}

/// **A question is answered to the tab that asked** — by its identity, not
/// to whichever of the Bot's tabs is in front when the answer comes. Two
/// tabs of one Bot: the second asks, the first comes to the front while the
/// question is up, and the yes is sent from the second.
#[test]
fn a_question_is_answered_to_the_tab_that_asked() {
    let (mut v, _w) = container();
    let bot = crate::bots::tests::bot(BotId::mint(), WorkspaceId::new(), "Scout", false);
    let (first, _first_answers, _) = push_bot_tab(&mut v, &bot);
    let first_at = v.tabs_mut().active();
    let (second, _second_answers, asking) = push_bot_tab(&mut v, &bot);
    assert!(v.choose_bot_lifecycle(bot.id, asking, MenuAction::ArchiveBot));
    assert!(
        v.tabs_mut().select(first_at),
        "the other tab comes in front"
    );
    v.settle_confirm(true);
    assert!(writes(&first).is_empty(), "never the tab in front");
    let sent = writes(&second);
    assert!(
        matches!(sent.as_slice(), [BotCommand::Archive { bot_id, .. }] if *bot_id == bot.id),
        "{sent:?}"
    );
    // A tab that closed meanwhile is asked nothing, and nothing is sent —
    // but that is said, never dropped in silence (the second review's
    // item 12).
    v.toast = None;
    assert!(v.choose_bot_lifecycle(bot.id, u64::MAX, MenuAction::TrashBot));
    assert!(writes(&first).is_empty() && writes(&second).is_empty());
    let said = |v: &MainView| {
        v.toast
            .as_ref()
            .map(|(toast, _)| toast.message().to_owned())
    };
    let gone = t(crate::format::lang(), Words::BotsAskingTabGone).to_owned();
    assert_eq!(said(&v), Some(gone.clone()));
    // A question answered after its tab closed: the same.
    v.toast = None;
    v.settle_bot_confirm(
        &ConfirmSubject::BotLifecycle {
            bot: bot.id,
            tab: u64::MAX,
            ask: Ask::Trash,
        },
        true,
    );
    assert_eq!(said(&v), Some(gone));
    assert!(writes(&first).is_empty() && writes(&second).is_empty());
}

/// **A Restore from the Trash tells every tab of the Bot**, not only one:
/// each says what it holds now rather than what it held. The Restore is
/// answered as `restore` answers it (`apps/koru-ai-server/src/worker/bots/
/// lifecycle.rs`): its progress, completed.
#[test]
fn a_restore_from_the_trash_tells_every_tab_of_the_bot() {
    let (mut v, _w) = container();
    let home = WorkspaceId::new();
    let mut bot = crate::bots::tests::bot(BotId::mint(), home, "Scout", true);
    let mut tabs = Vec::new();
    for _ in 0..2 {
        let (commands, answers, id) = push_bot_tab(&mut v, &bot);
        tabs.push((commands, answers, id));
    }
    // Each tab shows a refusal: an Archive the owner refused.
    for (commands, answers, id) in &tabs {
        let view = bot_view_by_id(&mut v, *id);
        assert!(view.begin_lifecycle(Ask::Archive));
        let request = commands
            .try_iter()
            .find_map(|command| match command {
                Command::Write { request, .. } => Some(request),
                _ => None,
            })
            .expect("sent");
        answers
            .send(crate::bots::link::Answer::Wrote {
                bot: bot.id,
                request,
                result: Err(crate::bots::link::Failure::Refused(
                    "revision_conflict".into(),
                )),
            })
            .unwrap();
        view.shown_pass(None);
        assert!(view.lifecycle_said().is_some_and(|said| said.refused));
    }
    // The Trash restores the Bot.
    let (link, trash_commands, trash_answers) = BotsLink::test_pair();
    v.bot_trash = crate::bots::trash::BotTrash::with_link(link);
    v.maintain_bot_trash();
    let source = BotRequestId::mint();
    bot.lifecycle = koru_ai_core::bots::BotLifecycle::Trashed;
    bot.held_by = Some(koru_ai_core::bots::BotLifecycleHolder {
        request_id: source,
        kind: BotLifecycleKind::Trash,
        completed_at_ms: 1,
    });
    v.bot_trash.listed_for_test(vec![bot.clone()], Vec::new());
    assert!(
        v.bot_trash
            .restore(crate::bots::trash::BotSubject::Bot(bot.id))
    );
    let request = trash_commands
        .try_iter()
        .find_map(|command| match command {
            Command::Write { request, .. } => Some(request),
            _ => None,
        })
        .expect("the Restore");
    trash_answers
        .send(crate::bots::link::Answer::Wrote {
            bot: bot.id,
            request,
            result: Ok(koru_ai_core::bots::BotResponse::Lifecycle {
                operation: koru_ai_core::bots::BotLifecycleProgress {
                    request_id: request,
                    bot_id: bot.id,
                    kind: BotLifecycleKind::Restore,
                    chat_id: None,
                    source_request_id: Some(source),
                    stage: koru_ai_core::bots::BotLifecycleStage::Completed,
                    refusal: None,
                    members: Vec::new(),
                    left_in_place: Vec::new(),
                    routines_needing_access: Vec::new(),
                    routines_still_on: Vec::new(),
                },
            }),
        })
        .unwrap();
    v.maintain_bot_trash();
    for (_, _, id) in &tabs {
        let view = bot_view_by_id(&mut v, *id);
        assert!(
            !view.lifecycle_said().is_some_and(|said| said.refused),
            "tab {id} was told: its old refusal is gone"
        );
    }
}

/// **A rename or a pause made in the Bot's tab reaches the roster at
/// once** — its row says the new name and *paused* — and the roster reads
/// its list again; it no longer waits to be hidden and shown (the first
/// window run's finding 4). The tab learns it as its read answers
/// (`read`, `apps/koru-ai-server/src/worker/bots/reads.rs`), as it does
/// after a rename is saved or a pause is taken.
#[test]
fn a_rename_or_a_pause_in_the_tab_reaches_the_roster_at_once() {
    use crate::bots::link::{Answer, Command};
    let (mut v, _w) = container();
    let bot = crate::bots::tests::bot(BotId::mint(), WorkspaceId::new(), "Scout", false);
    let (commands, answers, tab) = push_bot_tab(&mut v, &bot);
    v.explore
        .bots_mut()
        .listed_for_test(vec![crate::bots::roster::RosterBot::from(bot.clone())]);
    let view = bot_view_by_id(&mut v, tab);
    view.shown_pass(None);
    let seq = commands
        .try_iter()
        .find_map(|command| match command {
            Command::Read { seq, .. } => Some(seq),
            _ => None,
        })
        .expect("the tab reads its Bot");
    let mut renamed = bot.clone();
    renamed.config.name = "Scout Renamed".into();
    renamed.paused = true;
    renamed.revision += 1;
    answers
        .send(Answer::Read {
            seq,
            bot: bot.id,
            result: Ok(renamed),
        })
        .unwrap();
    bot_view_by_id(&mut v, tab).shown_pass(None);
    assert!(v.refresh_bot_tabs());
    let row = v.explore.bots().bots()[0].clone();
    assert_eq!(row.name, "Scout Renamed");
    assert!(row.paused, "paused, in the row");
    // Said once: a later pass with nothing new changes nothing.
    assert!(bot_view_by_id(&mut v, tab).take_roster_news().is_none());
}

/// The Bot tab with identity `id`.
fn bot_view_by_id(v: &mut MainView, id: u64) -> &mut BotView {
    let at = v
        .tabs_mut()
        .position(|tab| tab.id == id)
        .expect("the tab is open");
    match &mut v.tabs_mut().get_mut(at).expect("open").view {
        TabView::Bot(view) => view,
        _ => panic!("a Bot tab"),
    }
}

/// **A link's receipt offers Restore only where one press restores.** With
/// nothing listed yet it says only that the conversation is in the Trash,
/// and reads the owner's listing; the answer decides: a conversation that
/// went with its Bot's Trash is restored by the Bot's Restore (one press);
/// one trashed on its own before its Bot went too says the Bot comes back
/// first, and offers nothing. Answered as `list_trashed_bot_chats` answers,
/// `bot_held_by` included (`crates/koru-ai-sqlite/src/repository/bots/
/// reads.rs`).
#[test]
fn a_links_receipt_offers_restore_only_where_one_press_restores() {
    use crate::bots::link::Answer;
    use koru_ai_core::bots::{BotChatRestore, BotLifecycleHolder, BotLifecycleKind as Kind};
    let (mut v, _w) = container();
    let (link, commands, answers) = BotsLink::test_pair();
    v.bot_trash = crate::bots::trash::BotTrash::with_link(link);
    v.maintain_bot_trash();
    let home = WorkspaceId::new();
    let trash = BotRequestId::mint();
    let mut bot = crate::bots::tests::bot(BotId::mint(), home, "Writer", true);
    bot.lifecycle = koru_ai_core::bots::BotLifecycle::Trashed;
    bot.held_by = Some(BotLifecycleHolder {
        request_id: trash,
        kind: Kind::Trash,
        completed_at_ms: 1,
    });
    let (with_bot, on_its_own) = (koru_ai_ui::ChatId::new(), koru_ai_ui::ChatId::new());
    let mut went_with = crate::bots::tests::trashed_chat(
        bot.id,
        "Writer",
        with_bot,
        "Notes",
        (trash, Kind::Trash),
        BotChatRestore::Bot,
    );
    went_with.bot_held_by = bot.held_by.clone();
    let mut own = crate::bots::tests::trashed_chat(
        bot.id,
        "Writer",
        on_its_own,
        "Drafts",
        (BotRequestId::mint(), Kind::TrashChat),
        BotChatRestore::Bot,
    );
    own.bot_held_by = bot.held_by.clone();

    v.say_link_in_trash(with_bot);
    let (toast, payload) = v.toast.as_ref().expect("said at once");
    assert_eq!(toast.message(), "That conversation is in the Trash.");
    assert_eq!(toast.action(), None, "nothing offered before the listing");
    assert_eq!(
        *payload,
        crate::mainview::ToastPayload::BotChatInTrash { chat: with_bot }
    );
    // The owner's two listings answer.
    for command in commands.try_iter() {
        match command {
            Command::Lifecycle {
                seq,
                workspace,
                lifecycle,
            } => answers
                .send(Answer::Lifecycle {
                    seq,
                    workspace,
                    lifecycle,
                    result: Ok(vec![bot.clone()]),
                })
                .unwrap(),
            Command::TrashedChats { seq, workspace } => answers
                .send(Answer::TrashedChats {
                    seq,
                    workspace,
                    result: Ok(crate::bots::link::TrashedListing::all(vec![
                        went_with.clone(),
                        own.clone(),
                    ])),
                })
                .unwrap(),
            _ => panic!("the Trash's two reads"),
        }
    }
    v.maintain_bot_trash();
    let (toast, payload) = v.toast.as_ref().expect("said again");
    assert_eq!(
        toast.message(),
        "That conversation went to the Trash with its bot. Restoring the bot brings it back."
    );
    assert_eq!(toast.action(), Some("Restore"));
    assert_eq!(
        *payload,
        crate::mainview::ToastPayload::RestoreBotChat {
            bot: bot.id,
            chat: with_bot
        }
    );
    // Listed now: the other is decided at once, and offers nothing.
    v.say_link_in_trash(on_its_own);
    let (toast, _) = v.toast.as_ref().unwrap();
    assert_eq!(toast.action(), None);
    assert!(
        toast
            .message()
            .contains("Restore the bot from the Trash first"),
        "{}",
        toast.message()
    );
    assert!(commands.try_recv().is_err(), "nothing more was read");
}

/// **Empty Trash deletes Bot rows too** (Steven, 2026-11-24): it asks
/// first, saying in a paragraph of its own what a Bot takes with it and
/// what stays — the English-only body before it cannot carry another
/// language's sentence — then sends each row's delete to the Bot owner.
#[test]
fn empty_trash_asks_then_deletes_bot_rows_through_the_owner() {
    let (mut v, mut w) = container();
    let (link, commands, _answers) = BotsLink::test_pair();
    v.bot_trash = crate::bots::trash::BotTrash::with_link(link);
    v.bot_trash.set_workspace(Some(WorkspaceId::new()));
    let bot = BotId::mint();
    let chat = koru_ai_ui::ChatId::new();
    v.bot_trash.listed_for_test(
        Vec::new(),
        vec![crate::bots::tests::trashed_chat(
            bot,
            "Writer",
            chat,
            "Notes",
            (BotRequestId::mint(), BotLifecycleKind::TrashChat),
            koru_ai_core::bots::BotChatRestore::Conversation,
        )],
    );
    v.pending_empty_trash = Some(false);
    v.drain_trash_all(&mut w.ws);
    let (dialog, _) = v.confirm.as_ref().expect("it asked");
    let note = koru_i18n::t(koru_i18n::Lang::En, koru_i18n::Key::TrashEmptyBotsNote);
    assert!(
        dialog.body().ends_with(&format!("\n\n{note}")),
        "{}",
        dialog.body()
    );
    assert!(commands.try_recv().is_err(), "nothing before the answer");
    assert!(v.settle_confirm(true));
    v.drain_trash_all(&mut w.ws);
    let sent: Vec<_> = commands.try_iter().collect();
    assert!(
        sent.iter().any(|command| matches!(
            command,
            crate::bots::link::Command::Write { command, .. }
                if matches!(**command, BotCommand::DeleteChatForever { bot_id, chat_id, .. }
                    if bot_id == bot && chat_id == chat)
        )),
        "the conversation's delete went to the owner"
    );
}

// ------------------- Cancel is the default when a reply would be stopped

/// What the window knows of running work, case by case.
#[derive(Copy, Clone, Debug, PartialEq)]
enum Known {
    Running,
    NeedsYou,
    Idle,
    Unknown,
}

/// The three questions.
#[derive(Copy, Clone, Debug, PartialEq)]
enum Question {
    Archive,
    Trash,
    TrashConversation,
}

/// Ask `question` with the roster's activity read as `known` says: an
/// entry for `chat` running or waiting, as `list_activity` answers
/// (`apps/koru-ai-server/src/worker/bots/reads.rs`), none, or never read.
fn ask_with(question: Question, known: Known) -> (MainView, Receiver<Command>, Bot, u64) {
    let (mut v, commands, bot) = with_bot_tab();
    let tab = front(&mut v);
    // A whole Bot's question counts any of its conversations — here not the
    // one its tab shows; a conversation's, that conversation alone.
    let chat = koru_ai_ui::ChatId::new();
    let entries = |state| {
        vec![koru_ai_core::bots::BotActivity {
            bot_id: bot.id,
            chat_id: chat,
            state,
        }]
    };
    let read = match known {
        Known::Running => Some(entries(koru_ai_core::bots::BotActivityState::Running)),
        Known::NeedsYou => Some(entries(koru_ai_core::bots::BotActivityState::NeedsYou)),
        Known::Idle => Some(Vec::new()),
        Known::Unknown => None,
    };
    if let Some(read) = read {
        v.explore
            .bots_mut()
            .activity_read_for_test(read, false, std::time::Instant::now());
    }
    let asked = match question {
        Question::Archive => v.choose_bot_lifecycle(bot.id, tab, MenuAction::ArchiveBot),
        Question::Trash => v.choose_bot_lifecycle(bot.id, tab, MenuAction::TrashBot),
        Question::TrashConversation => v.ask_trash_bot_conversation(bot.id, tab, chat),
    };
    assert!(asked, "{question:?} {known:?}: it asks");
    (v, commands, bot, tab)
}

/// The window's published tree while its question stands: the dialog.
fn dialog_node(v: &MainView) -> koru_workspace_host::accessibility::SemanticNode {
    let tree = v.semantics(
        koru_workspace_host::accessibility::ViewSlot::from_raw(1),
        koru_workspace_host::accessibility::Scope::Whole,
    );
    fn find(
        nodes: &[koru_workspace_host::accessibility::SemanticNode],
    ) -> Option<koru_workspace_host::accessibility::SemanticNode> {
        nodes.iter().find_map(|node| {
            (node.role == accesskit::Role::Dialog)
                .then(|| node.clone())
                .or_else(|| find(&node.children))
        })
    }
    find(&tree).expect("the question is published")
}

/// **Cancel is the default when an Archive, a Trash or a conversation's
/// Trash will stop work running now** (QUESTIONS O46, the owner's): a reply
/// running or waiting on the person — in any of the Bot's conversations for
/// the whole Bot, in that conversation for its Trash — or work the window
/// cannot rule out (the activity never read). The question then says a
/// reply will be stopped when it knows one is. Only a known idle keeps
/// Enter confirming, with the words as they always were. For every case:
/// Enter presses the default, Escape cancels, Tab reaches both answers, and
/// the published tree marks the default — and only it — as the default
/// button.
#[test]
fn cancel_is_the_default_when_the_question_would_stop_a_reply_running_now() {
    use koru_ui::confirm::Outcome;
    use winit::keyboard::NamedKey;
    let lang = crate::format::lang();
    for question in [
        Question::Archive,
        Question::Trash,
        Question::TrashConversation,
    ] {
        for known in [Known::Running, Known::NeedsYou, Known::Idle, Known::Unknown] {
            let case = format!("{question:?} {known:?}");
            let (mut v, commands, _bot, _tab) = ask_with(question, known);
            let conversation = question == Question::TrashConversation;
            let (dialog, _) = v.confirm.as_ref().expect("it asks");
            let default = if known == Known::Idle {
                Outcome::Confirm
            } else {
                Outcome::Cancel
            };
            assert_eq!(dialog.default_action(), Some(default), "{case}");
            let lead = match (known, conversation) {
                (Known::Running, false) => Some(Words::BotsStopsRunning),
                (Known::NeedsYou, false) => Some(Words::BotsStopsWaiting),
                (Known::Running, true) => Some(Words::BotsConversationStopsRunning),
                (Known::NeedsYou, true) => Some(Words::BotsConversationStopsWaiting),
                _ => None,
            };
            let leads = [
                Words::BotsStopsRunning,
                Words::BotsStopsWaiting,
                Words::BotsConversationStopsRunning,
                Words::BotsConversationStopsWaiting,
            ];
            match lead {
                Some(words) => assert!(
                    dialog
                        .body()
                        .starts_with(&format!("{}\n\n", t(lang, words))),
                    "{case}: {}",
                    dialog.body()
                ),
                None => assert!(
                    leads
                        .iter()
                        .all(|words| !dialog.body().contains(t(lang, *words))),
                    "{case}: nothing said to be running: {}",
                    dialog.body()
                ),
            }
            // **What is said of running work is what the window knows**
            // (the fourth window run): stopped when it runs or waits; nothing
            // of it when the window knows nothing runs, for a whole Bot too;
            // a sentence true either way when it does not know.
            let body = match (question, known) {
                (Question::Archive, Known::Running | Known::NeedsYou) => Words::BotsArchiveBody,
                (Question::Archive, Known::Idle) => Words::BotsArchiveBodyIdle,
                (Question::Archive, Known::Unknown) => Words::BotsArchiveBodyUnknown,
                (Question::Trash, Known::Running | Known::NeedsYou) => Words::BotsTrashBody,
                (Question::Trash, Known::Idle) => Words::BotsTrashBodyIdle,
                (Question::Trash, Known::Unknown) => Words::BotsTrashBodyUnknown,
                (Question::TrashConversation, Known::Running | Known::NeedsYou) => {
                    Words::BotsTrashConversationBody
                }
                (Question::TrashConversation, Known::Idle) => Words::BotsTrashConversationBodyIdle,
                (Question::TrashConversation, Known::Unknown) => {
                    Words::BotsTrashConversationBodyUnknown
                }
            };
            // A whole Bot's question ends with what happens to its Routines
            // (P4.3): this tab has not read them, so it says any it has.
            let ending = match question {
                Question::TrashConversation => t(lang, body).to_owned(),
                _ => format!(
                    "{}\n\n{}",
                    t(lang, body),
                    t(lang, Words::BotsRoutinesWillPauseAny)
                ),
            };
            assert!(
                dialog.body().ends_with(&ending),
                "{case}: {:?}: {}",
                body,
                dialog.body()
            );
            assert_eq!(
                dialog.body().contains("Its running work is stopped"),
                matches!(known, Known::Running | Known::NeedsYou),
                "{case}: said to be stopped only where work runs: {}",
                dialog.body()
            );
            if conversation {
                assert!(
                    dialog.body().contains("other conversations keep running"),
                    "{case}: what always happens is still said"
                );
            }
            // The tree marks the default answer, and only it.
            v.seat_accessibility(koru_workspace_host::accessibility::WindowSlot::from_raw(1));
            let node = dialog_node(&v);
            assert_eq!(
                node.label.as_deref(),
                Some(dialog_title(&v).as_str()),
                "{case}"
            );
            let defaults: Vec<_> = node
                .children
                .iter()
                .filter(|child| child.role == accesskit::Role::DefaultButton)
                .filter_map(|child| child.label.clone())
                .collect();
            let cancel = t(lang, Words::BotsDialogCancel).to_owned();
            let expected = if default == Outcome::Cancel {
                cancel.clone()
            } else {
                dialog_verb(question, lang)
            };
            assert_eq!(defaults, [expected], "{case}");
            let answers = node
                .children
                .iter()
                .filter(|child| {
                    matches!(
                        child.role,
                        accesskit::Role::Button | accesskit::Role::DefaultButton
                    )
                })
                .count();
            assert_eq!(answers, 2, "{case}: both answers published");
            // The question's words are text in the dialog, first, and its
            // description — never only drawn.
            let body = dialog_body(&v);
            assert_eq!(node.description.as_deref(), Some(body.as_str()), "{case}");
            assert_eq!(
                node.children
                    .first()
                    .map(|child| (child.role, child.label.clone())),
                Some((accesskit::Role::Label, Some(body))),
                "{case}: the body is published as text"
            );
            // What is drawn ringed is what Enter presses.
            let (dialog, _) = v.confirm.as_ref().unwrap();
            assert_eq!(dialog.focused(), Some(default), "{case}: the ring");
            // The keyboard, **as a real key enters**: the window's own
            // `View::key`, which the shell calls for every press
            // (`koru_workspace_host::app`, `WindowEvent::KeyboardInput`).
            // Enter presses the ringed default, so a Cancel sends nothing
            // and a yes sends.
            let mut ws =
                koru_core::schema::WorkspaceDoc::create(koru_core::WorkspaceId::new(), "t")
                    .expect("a document");
            assert!(press(&mut v, &mut ws, NamedKey::Enter), "{case}");
            assert!(v.confirm.is_none(), "{case}: answered");
            let sent = writes(&commands);
            assert_eq!(
                sent.is_empty(),
                default == Outcome::Cancel,
                "{case}: {sent:?}"
            );
            // Escape cancels, whatever the default.
            let (mut v, commands, _bot, _tab) = ask_with(question, known);
            assert!(press(&mut v, &mut ws, NamedKey::Escape));
            assert!(
                v.confirm.is_none() && writes(&commands).is_empty(),
                "{case}"
            );
            // Tab moves the ring from the default to the other answer and
            // back, and Enter follows the ring.
            let (mut v, commands, _bot, _tab) = ask_with(question, known);
            let other = if default == Outcome::Cancel {
                Outcome::Confirm
            } else {
                Outcome::Cancel
            };
            for (step, ringed) in [(1, other), (2, default)] {
                assert!(press(&mut v, &mut ws, NamedKey::Tab));
                let (dialog, _) = v.confirm.as_ref().unwrap();
                assert_eq!(dialog.focused(), Some(ringed), "{case}: Tab {step}");
                assert_eq!(dialog.default_action(), Some(ringed), "{case}: Tab {step}");
            }
            assert!(press(&mut v, &mut ws, NamedKey::Tab));
            assert!(press(&mut v, &mut ws, NamedKey::Enter));
            assert_eq!(
                writes(&commands).is_empty(),
                other == Outcome::Cancel,
                "{case}: Enter on the ringed other answer"
            );
        }
    }
}

/// A key pressed on the window as the shell hands it over.
fn press(
    v: &mut MainView,
    ws: &mut koru_core::schema::WorkspaceDoc,
    key: winit::keyboard::NamedKey,
) -> bool {
    koru_workspace_host::View::key(
        v,
        ws,
        &winit::keyboard::Key::Named(key),
        None,
        winit::keyboard::ModifiersState::empty(),
    )
}

/// The question's title, as asked.
fn dialog_title(v: &MainView) -> String {
    v.confirm
        .as_ref()
        .map(|(dialog, _)| dialog.title().to_owned())
        .unwrap_or_default()
}

/// The question's body, as asked.
fn dialog_body(v: &MainView) -> String {
    v.confirm
        .as_ref()
        .map(|(dialog, _)| dialog.body().to_owned())
        .unwrap_or_default()
}

/// The answering button's word for `question`.
fn dialog_verb(question: Question, lang: koru_i18n::Lang) -> String {
    t(
        lang,
        match question {
            Question::Archive => Words::BotsArchiveConfirm,
            Question::Trash | Question::TrashConversation => Words::BotsTrashConfirm,
        },
    )
    .to_owned()
}

/// **The tab's own conversation is evidence of work running**: with no
/// activity read, a reply the tab shows running makes Cancel the default
/// and says so. A click on the published default answer cancels, as a
/// press would, and sends nothing; a click on the other confirms.
#[test]
fn the_tabs_own_running_reply_makes_cancel_the_default_and_a_click_answers() {
    use koru_ui::confirm::Outcome;
    let (mut v, commands, bot) = with_bot_tab();
    let tab = front(&mut v);
    let TabView::Bot(view) = &mut v.tabs_mut().active_mut().view else {
        panic!("a Bot tab");
    };
    view.conversation_mut()
        .expect("bound")
        .set_status(koru_chats_ui::ChatStatus::Working, false);
    assert!(v.choose_bot_lifecycle(bot.id, tab, MenuAction::ArchiveBot));
    let (dialog, _) = v.confirm.as_ref().expect("it asks");
    assert_eq!(dialog.default_action(), Some(Outcome::Cancel));
    let lang = crate::format::lang();
    assert!(dialog.body().starts_with(t(lang, Words::BotsStopsRunning)));
    v.seat_accessibility(koru_workspace_host::accessibility::WindowSlot::from_raw(1));
    let node = dialog_node(&v);
    let mut ws = koru_core::schema::WorkspaceDoc::create(koru_core::WorkspaceId::new(), "t")
        .expect("a document");
    let default = node
        .children
        .iter()
        .find(|child| child.role == accesskit::Role::DefaultButton)
        .expect("a default")
        .occurrence;
    assert!(v.accessibility_action(&mut ws, default, accesskit::Action::Click, None));
    assert!(v.confirm.is_none(), "answered");
    assert!(writes(&commands).is_empty(), "Cancel sends nothing");
    assert!(v.choose_bot_lifecycle(bot.id, tab, MenuAction::ArchiveBot));
    let other = dialog_node(&v)
        .children
        .iter()
        .find(|child| child.role == accesskit::Role::Button)
        .expect("the other answer")
        .occurrence;
    assert!(v.accessibility_action(&mut ws, other, accesskit::Action::Click, None));
    let sent = writes(&commands);
    assert!(
        matches!(sent.as_slice(), [BotCommand::Archive { bot_id, .. }] if *bot_id == bot.id),
        "{sent:?}"
    );
}

// ------------------------------------------------ renaming a conversation

/// A page of `bot`'s conversations as `list_bot_chats` answers it
/// (`apps/koru-ai-server/src/worker/bots/reads.rs`): the main one first,
/// each with its title and its Bot's label.
fn conversation_page(
    bot: &Bot,
    rows: &[(koru_ai_ui::ChatId, koru_ai_core::bots::BotChatPurpose, &str)],
) -> koru_ai_core::bots::BotChatPage {
    let mut conversations = Vec::new();
    for (chat, purpose, title) in rows {
        let mut listed = crate::bots::tests::trashed_chat(
            bot.id,
            &bot.config.name,
            *chat,
            title,
            (BotRequestId::mint(), BotLifecycleKind::TrashChat),
            koru_ai_core::bots::BotChatRestore::Conversation,
        )
        .conversation;
        listed.label.purpose = *purpose;
        conversations.push(listed);
    }
    koru_ai_core::bots::BotChatPage {
        view: None,
        chats: conversations,
        next_cursor: None,
    }
}

/// A wide window with a Bot tab in front whose list holds its main
/// conversation (titled with the Bot's name, as the owner makes it) and
/// *Plan the launch*, laid out by a frame as the window draws one.
fn renaming_window() -> (
    MainView,
    koru_workspace::Workspace,
    Bot,
    koru_ai_ui::ChatId,
    u64,
) {
    let (mut v, workspace) = container();
    koru_workspace_host::View::set_viewport(&mut v, 1400.0, 800.0);
    let bot = crate::bots::tests::bot(BotId::mint(), WorkspaceId::new(), "Scout", false);
    let other = koru_ai_ui::ChatId::new();
    let (link, commands, answers) = BotsLink::test_pair();
    // Both ends stay open for the test's life.
    std::mem::forget(answers);
    std::mem::forget(commands);
    let mut view = BotView::with_link(bot.id, bot.main_chat, link);
    view.know_bot_for_test(bot.clone());
    let page = conversation_page(
        &bot,
        &[
            (
                bot.main_chat,
                koru_ai_core::bots::BotChatPurpose::Main,
                "Scout",
            ),
            (
                other,
                koru_ai_core::bots::BotChatPurpose::Additional,
                "Plan the launch",
            ),
        ],
    );
    view.listed_for_test(page.clone());
    view.toggle_conversation_list();
    let tab = Tab::bot(view);
    let id = tab.id;
    v.tabs_mut().push(tab);
    let (roster_link, roster_commands, roster_answers) = BotsLink::test_pair();
    std::mem::forget(roster_commands);
    std::mem::forget(roster_answers);
    *v.explore.bots_mut() = crate::bots::BotsRoster::with_link(roster_link);
    let home = v
        .current_workspace()
        .map(|id| WorkspaceId::from_uuid(id.as_uuid()));
    v.explore.bots_mut().set_workspace(home);
    v.show_navigator(crate::panes::explore::NavigatorMode::Bots);
    v.explore
        .bots_mut()
        .listed_for_test(vec![bot.clone().into()]);
    v.sidebar
        .advance(std::time::Instant::now() + std::time::Duration::from_secs(5));
    lay_out(&mut v, &workspace);
    (v, workspace, bot, other, id)
}

/// The navigator's normal host pass, followed by a drawn frame. A navigator
/// gesture requests a conversation; the host's maintain pass opens it.
fn lay_out(v: &mut MainView, workspace: &koru_workspace::Workspace) {
    v.maintain_bots();
    v.relayout();
    v.draw_frame(
        &mut vello::Scene::new(),
        workspace,
        &koru_draw::ImageCache::new(),
        vello::kurbo::Affine::IDENTITY,
        false,
        (-1.0, -1.0),
    );
}

/// The front Bot tab.
fn front_bot(v: &mut MainView) -> &mut BotView {
    match &mut v.tabs_mut().active_mut().view {
        TabView::Bot(view) => view,
        _ => panic!("a Bot tab in front"),
    }
}

/// The centre of `chat`'s row, in the window's coordinates.
fn row_centre(v: &mut MainView, chat: koru_ai_ui::ChatId) -> (f32, f32) {
    let area = v.focused_view_rect();
    let row = front_bot(v)
        .rename_rect(chat)
        .expect("the conversation is in the Bot tab list");
    (area.x + row.x + row.w * 0.5, area.y + row.y + row.h * 0.5)
}

/// Type `text` into whatever has the keyboard, as the shell hands keys.
fn type_text(v: &mut MainView, ws: &mut koru_core::schema::WorkspaceDoc, text: &str) {
    for c in text.chars() {
        let s = c.to_string();
        koru_workspace_host::View::key(
            v,
            ws,
            &winit::keyboard::Key::Character(s.as_str().into()),
            Some(&s),
            winit::keyboard::ModifiersState::empty(),
        );
    }
}

/// **A Bot's conversation is renamed in its row as an ordinary chat is in
/// the Chats list** (the third window run: its row menu offered only *Move
/// conversation to Trash*, and `F2` did nothing). Through the window as a
/// person reaches it: a right-click on the row (`View::context_menu`) opens
/// the row menu with *Rename…* first and enabled, Enter on it opens the
/// window's inline field over the row with the title selected, typing
/// replaces it and Enter hands the new title to the conversation's chat
/// surface; Escape cancels and sends nothing; `F2` over a row opens the same
/// field, and the main conversation — titled with the Bot's name — starts
/// empty and is renamed too.
#[test]
fn a_bot_conversation_is_renamed_in_its_row_as_a_chat_is() {
    use winit::keyboard::NamedKey;
    let (mut v, mut workspace, bot, other, tab) = renaming_window();
    let ws = &mut workspace.ws;

    // The row menu, from a right-click on the row.
    let (x, y) = row_centre(&mut v, other);
    assert!(koru_workspace_host::View::context_menu(&mut v, ws, x, y));
    let menu = v.menu.as_ref().expect("the row's menu");
    assert_eq!(
        menu.subject,
        MenuSubject::BotConversation {
            bot: bot.id,
            chat: other,
            tab
        }
    );
    assert_eq!(
        menu.items(),
        [
            MenuAction::RenameAiChat,
            MenuAction::ViewMetrics,
            MenuAction::TrashBotConversation
        ]
    );
    assert_eq!(v.enabled_items(menu), [true, true, true]);

    // Enter on *Rename…*: the field over the row, the title selected.
    assert!(press(&mut v, ws, NamedKey::Enter));
    assert!(v.menu.is_none());
    let field = v.workspace_rename.as_ref().expect("the inline field");
    assert!(matches!(
        field.target,
        crate::mainview::workspace_rename::Target::BotChat { chat, .. } if chat == other
    ));
    let area = v.focused_view_rect();
    let local = front_bot(&mut v)
        .rename_rect(other)
        .expect("the tab list row");
    let row = koru_draw::geometry::Rect::new(area.x + local.x, area.y + local.y, local.w, local.h);
    assert_eq!(
        v.workspace_rename_row(),
        Some(row),
        "the field stands over the row"
    );
    type_text(&mut v, ws, "Budget review");
    assert!(press(&mut v, ws, NamedKey::Enter));
    assert!(v.workspace_rename.is_none(), "Enter commits");
    assert_eq!(
        front_bot(&mut v).renames_sent(),
        [(other, "Budget review".to_owned())]
    );

    // F2 over the row opens the same field; Escape sends nothing.
    koru_workspace_host::View::mouse_move(&mut v, x, y);
    assert!(press(&mut v, ws, NamedKey::F2));
    assert!(v.workspace_rename.is_some(), "F2 over the row");
    type_text(&mut v, ws, "Thrown away");
    assert!(press(&mut v, ws, NamedKey::Escape));
    assert!(v.workspace_rename.is_none(), "Escape cancels");
    assert_eq!(front_bot(&mut v).renames_sent().len(), 1, "nothing sent");

    // The main conversation: its row reads *Main conversation*, the field
    // starts empty, and it is renamed as any other.
    let (mx, my) = row_centre(&mut v, bot.main_chat);
    koru_workspace_host::View::mouse_move(&mut v, mx, my);
    assert!(press(&mut v, ws, NamedKey::F2));
    let field = v.workspace_rename.as_mut().expect("F2 over the main row");
    assert_eq!(
        field.dictation_field().value(),
        "",
        "no name of its own yet"
    );
    type_text(&mut v, ws, "Kickoff");
    assert!(press(&mut v, ws, NamedKey::Enter));
    assert_eq!(
        front_bot(&mut v).renames_sent().last(),
        Some(&(bot.main_chat, "Kickoff".to_owned()))
    );
}

#[test]
fn conversation_metrics_opens_by_keyboard_without_changing_the_bots_main_chat() {
    use winit::keyboard::NamedKey;
    let (mut v, mut workspace, bot, other, tab) = renaming_window();
    let (x, y) = row_centre(&mut v, other);
    assert!(koru_workspace_host::View::context_menu(
        &mut v,
        &mut workspace.ws,
        x,
        y
    ));
    assert!(press(&mut v, &mut workspace.ws, NamedKey::ArrowDown));
    v.window_focused = false;
    assert!(press(&mut v, &mut workspace.ws, NamedKey::Enter));
    assert!(matches!(v.tabs().active_tab().view, TabView::BotMetrics(_)));
    assert_eq!(
        v.asking_bot_tab(tab, bot.id).unwrap().chat_id(),
        bot.main_chat
    );
}

#[test]
fn the_main_conversation_menu_offers_rename_and_metrics_without_trash() {
    let (mut v, mut workspace, bot, _other, tab) = renaming_window();
    let (x, y) = row_centre(&mut v, bot.main_chat);
    assert!(koru_workspace_host::View::context_menu(
        &mut v,
        &mut workspace.ws,
        x,
        y
    ));
    assert_eq!(
        v.menu.as_ref().unwrap().items(),
        [MenuAction::RenameAiChat, MenuAction::ViewMetrics]
    );
    v.menu = None;
    assert!(!v.ask_trash_bot_conversation(bot.id, tab, bot.main_chat));
    assert!(v.confirm.is_none());
}

/// **Not offered, and refused in its sentence if asked**, while the owner
/// would refuse it: an operation of the Bot moving (`bot_lifecycle_pending`
/// — the row menu's *Rename…* dims and `F2` says why) and an archived Bot,
/// whose conversations are read-only (`bot_archived` — its rows offer no
/// menu at all, and `F2` says why). Nothing is sent and no field opens. The
/// sentences are the owner's refusals' own (`BOT_REFUSALS`).
#[test]
fn a_rename_the_owner_would_refuse_is_not_offered_and_says_why() {
    use winit::keyboard::NamedKey;
    let (mut v, mut workspace, _bot, other, _tab) = renaming_window();

    // An operation of the Bot on its way: an additional conversation's Trash.
    // The retained status notice says so; the navigator keeps its geometry.
    assert!(front_bot(&mut v).trash_conversation(other));
    lay_out(&mut v, &workspace);
    let ws = &mut workspace.ws;
    let (x, y) = row_centre(&mut v, other);
    assert!(koru_workspace_host::View::context_menu(&mut v, ws, x, y));
    let menu = v.menu.as_ref().expect("the row's menu");
    assert_eq!(
        v.enabled_items(menu),
        [false, true, false],
        "only reads stay available"
    );
    assert!(press(&mut v, ws, NamedKey::Escape));
    koru_workspace_host::View::mouse_move(&mut v, x, y);
    assert!(press(&mut v, ws, NamedKey::F2));
    assert!(v.workspace_rename.is_none(), "no field");
    assert_eq!(front_bot(&mut v).list_notice(), Some(Words::BotsErrPending));

    // An archived Bot.
    let (mut v, mut workspace, mut bot, other, _tab) = renaming_window();
    bot.lifecycle = koru_ai_core::bots::BotLifecycle::Archived;
    front_bot(&mut v).know_bot_for_test(bot.clone());
    lay_out(&mut v, &workspace);
    let ws = &mut workspace.ws;
    let (x, y) = row_centre(&mut v, other);
    koru_workspace_host::View::context_menu(&mut v, ws, x, y);
    assert!(v.menu.is_none(), "an archived Bot's rows offer no menu");
    koru_workspace_host::View::mouse_move(&mut v, x, y);
    assert!(press(&mut v, ws, NamedKey::F2));
    assert!(v.workspace_rename.is_none(), "no field");
    assert_eq!(
        front_bot(&mut v).list_notice(),
        Some(Words::BotsErrArchived)
    );
    assert!(front_bot(&mut v).renames_sent().is_empty());
}

/// **A rename the owner refuses says why under the list, and the row keeps
/// its name** (the fourth window run: a rename sent from an archived Bot's
/// tab was refused in silence — the log said only *AI UI received a client
/// failure*). Entered as a person renames: `F2` over the row, the title
/// typed, Enter. The refusal comes back where the surface's reader hands
/// it on (`client.ai().rename_chat`'s failure, koru-ai-ui `reader.rs`),
/// with each code the owner refuses a Bot conversation's rename with; the
/// sentence is the refusal's own (`general_refusal_words`).
#[test]
fn a_refused_rename_says_the_owners_reason_and_the_row_keeps_its_name() {
    use winit::keyboard::NamedKey;
    for (code, words) in [
        (crate::bots::settings::BOT_ARCHIVED, Words::BotsErrArchived),
        (crate::bots::settings::BOT_PENDING, Words::BotsErrPending),
        (crate::bots::settings::BOT_TRASHED, Words::BotsErrTrashed),
        (
            crate::bots::settings::BOT_TRASHED_BOT,
            Words::BotsErrBotTrashed,
        ),
    ] {
        let (mut v, mut workspace, _bot, other, _tab) = renaming_window();
        let ws = &mut workspace.ws;
        let (x, y) = row_centre(&mut v, other);
        koru_workspace_host::View::mouse_move(&mut v, x, y);
        assert!(press(&mut v, ws, NamedKey::F2));
        type_text(&mut v, ws, "Budget review");
        assert!(press(&mut v, ws, NamedKey::Enter));
        assert_eq!(
            front_bot(&mut v).renames_sent(),
            [(other, "Budget review".to_owned())]
        );
        assert_eq!(front_bot(&mut v).list_notice(), None);

        front_bot(&mut v)
            .conversation_mut()
            .expect("the conversation is bound")
            .pretend_rename_refused(other, code);
        lay_out(&mut v, &workspace);
        let view = front_bot(&mut v);
        assert_eq!(view.list_notice(), Some(words), "{code}: says why");
        assert!(
            view.conversation_titles()
                .iter()
                .any(|(chat, title)| *chat == other && title == "Plan the launch"),
            "{code}: the row keeps its name: {:?}",
            view.conversation_titles()
        );
    }
}

/// The in-tab conversation list preserves Rename, Trash and Open after the
/// navigator's sub-rows are removed.
#[test]
fn tab_conversation_list_keeps_keyboard_rename_trash_and_open() {
    use winit::keyboard::NamedKey;
    let (mut v, mut workspace, _bot, other, _tab) = renaming_window();
    koru_workspace_host::View::set_viewport(&mut v, 940.0, 620.0);
    lay_out(&mut v, &workspace);
    assert!(front_bot(&mut v).compact_list_shown());
    v.chrome_focus = None;
    v.explore.clear_focus();
    koru_workspace_host::View::mouse_move(&mut v, -1.0, -1.0);
    for _ in 0..3 {
        if front_bot(&mut v).rename_target(None) == Some(other) {
            break;
        }
        assert!(press(&mut v, &mut workspace.ws, NamedKey::ArrowDown));
    }
    assert_eq!(front_bot(&mut v).rename_target(None), Some(other));
    assert!(press(&mut v, &mut workspace.ws, NamedKey::F2));
    assert!(
        matches!(v.workspace_rename.as_ref().map(|field| field.target),
        Some(crate::mainview::workspace_rename::Target::BotChat { chat, .. }) if chat == other)
    );
    assert!(press(&mut v, &mut workspace.ws, NamedKey::Escape));
    assert!(press(&mut v, &mut workspace.ws, NamedKey::Delete));
    lay_out(&mut v, &workspace);
    v.drain_bot_lifecycle_asks();
    assert!(matches!(v.confirm.as_ref().map(|(_, subject)| subject),
        Some(ConfirmSubject::TrashBotConversation { chat, .. }) if *chat == other));
    assert!(press(&mut v, &mut workspace.ws, NamedKey::Escape));
    assert!(press(&mut v, &mut workspace.ws, NamedKey::Enter));
    lay_out(&mut v, &workspace);
    assert!(v.drain_bot_child_open());
    lay_out(&mut v, &workspace);
    assert_eq!(front_bot(&mut v).chat_id(), other);
    assert!(!front_bot(&mut v).compact_list_shown());
}
/// **A conversation the tab has read and finds idle is known idle**, with
/// no roster activity read at all (the fourth window run: the roster's read
/// is fresh for 30 s and never refreshed on a timer, so the question for an
/// idle conversation almost always said its running work is stopped, with
/// Cancel the default). Entered as a person asks it: a click on the row
/// gives the list the keyboard, Delete asks. The tab's own conversation,
/// read empty (as the service answers a read, `read_chat`), is asked about
/// with no word of stopping work and Enter confirming; another
/// conversation, which the tab has not read, is asked about with the
/// sentence true either way and Cancel the default.
#[test]
fn the_tabs_own_idle_conversation_is_asked_about_as_idle_without_the_roster() {
    use koru_ui::confirm::Outcome;
    use winit::keyboard::NamedKey;
    let lang = crate::format::lang();
    let (mut v, mut workspace, bot, other, _tab) = renaming_window();
    front_bot(&mut v)
        .conversation_mut()
        .expect("bound")
        .pretend_read(bot.main_chat);
    assert!(
        v.explore
            .bots()
            .activity_now(std::time::Instant::now())
            .is_none(),
        "no roster activity read"
    );
    for (chat, default, body) in [
        (
            other,
            Outcome::Cancel,
            Words::BotsTrashConversationBodyUnknown,
        ),
        (
            other,
            Outcome::Confirm,
            Words::BotsTrashConversationBodyIdle,
        ),
    ] {
        if front_bot(&mut v).chat_id() != chat {
            lay_out(&mut v, &workspace);
            let ws = &mut workspace.ws;
            let (x, y) = row_centre(&mut v, chat);
            koru_workspace_host::View::mouse_down(&mut v, ws, x, y, false);
            koru_workspace_host::View::mouse_up(&mut v, ws);
            // A click opens the row in its own tab (or focuses the tab on it).
            lay_out(&mut v, &workspace);
            v.drain_bot_child_open();
            lay_out(&mut v, &workspace);
            assert_eq!(front_bot(&mut v).chat_id(), chat);
        }
        if front_bot(&mut v).conversation_titles().is_empty() {
            let page = conversation_page(
                &bot,
                &[
                    (
                        bot.main_chat,
                        koru_ai_core::bots::BotChatPurpose::Main,
                        "Scout",
                    ),
                    (
                        other,
                        koru_ai_core::bots::BotChatPurpose::Additional,
                        "Plan the launch",
                    ),
                ],
            );
            front_bot(&mut v).listed_for_test(page);
        }
        if default == Outcome::Confirm {
            front_bot(&mut v)
                .conversation_mut()
                .expect("bound")
                .pretend_read(other);
        }
        if !front_bot(&mut v).compact_list_shown() {
            front_bot(&mut v).toggle_conversation_list();
        }
        lay_out(&mut v, &workspace);
        let ws = &mut workspace.ws;
        assert!(press(&mut v, ws, NamedKey::Delete), "{chat:?}");
        lay_out(&mut v, &workspace);
        v.drain_bot_lifecycle_asks();
        let (dialog, _) = v.confirm.as_ref().expect("it asks");
        assert_eq!(dialog.default_action(), Some(default), "{chat:?}");
        assert_eq!(dialog.body(), t(lang, body), "{chat:?}");
        let ws = &mut workspace.ws;
        assert!(press(&mut v, ws, NamedKey::Escape));
        assert!(v.confirm.is_none());
    }
}

/// **A message typed in one of a Bot's conversations stays with that
/// conversation** (the fourth window run: one composer draft followed the
/// tab across the Bot's conversations, as text typed in one appeared in the
/// others). Entered as a person does it: a click on a row opens or focuses
/// that conversation's tab, Escape gives the keyboard to the composer, and the
/// words are typed through `MainView::key`. Moving away and back gives
/// each conversation its own unsent words.
#[test]
fn an_unsent_message_stays_with_the_conversation_it_was_typed_in() {
    use winit::keyboard::NamedKey;
    let (mut v, mut workspace, bot, other, _tab) = renaming_window();
    let typed = |v: &mut MainView| {
        front_bot(v)
            .conversation_mut()
            .expect("bound")
            .composer_text()
    };
    let go_to = |v: &mut MainView, workspace: &mut koru_workspace::Workspace, chat| {
        if !front_bot(v).compact_list_shown() {
            front_bot(v).toggle_conversation_list();
        }
        lay_out(v, workspace);
        let (x, y) = row_centre(v, chat);
        let ws = &mut workspace.ws;
        koru_workspace_host::View::mouse_down(v, ws, x, y, false);
        koru_workspace_host::View::mouse_up(v, ws);
        lay_out(v, workspace);
        v.drain_bot_child_open();
        lay_out(v, workspace);
        assert_eq!(front_bot(v).chat_id(), chat);
        if front_bot(v).conversation_titles().is_empty() {
            let page = conversation_page(
                &bot,
                &[
                    (
                        bot.main_chat,
                        koru_ai_core::bots::BotChatPurpose::Main,
                        "Scout",
                    ),
                    (
                        other,
                        koru_ai_core::bots::BotChatPurpose::Additional,
                        "Plan the launch",
                    ),
                ],
            );
            front_bot(v).listed_for_test(page);
        }
        // The click gave the list the keyboard; Escape gives it back.
        if front_bot(v).focus().is_some() {
            press(v, &mut workspace.ws, NamedKey::Escape);
        }
        assert_eq!(front_bot(v).focus(), None);
    };
    go_to(&mut v, &mut workspace, bot.main_chat);
    type_text(&mut v, &mut workspace.ws, "For the main one");
    assert_eq!(typed(&mut v), "For the main one");

    go_to(&mut v, &mut workspace, other);
    assert_eq!(
        typed(&mut v),
        "",
        "another conversation's composer is its own"
    );
    type_text(&mut v, &mut workspace.ws, "Launch notes");

    go_to(&mut v, &mut workspace, bot.main_chat);
    assert_eq!(typed(&mut v), "For the main one", "given back");
    go_to(&mut v, &mut workspace, other);
    assert_eq!(typed(&mut v), "Launch notes");
}

#[test]
fn trashing_a_room_closes_its_tab_shows_undo_toast_and_lists_in_default_trash() {
    use crate::bots::link::Answer;
    use koru_ai_core::bots::references::{ReferenceParticipant, RoomInfo, RoomThread};
    let (mut v, workspace) = on_document();
    let home = WorkspaceId::new();
    v.tabs_mut().active_mut().home = Some(koru_core::WorkspaceId::from_uuid(home.as_uuid()));
    let bot = crate::bots::tests::bot(BotId::mint(), home, "Scout", false);
    let room_id = koru_ai_core::ChatId::new();
    let source = uuid::Uuid::new_v4();
    let room = RoomThread {
        thread: room_id.as_uuid(),
        bot: Some(bot.id.as_uuid()),
        settings_revision: Some(1),
        title: "Sprint Room".into(),
        revision: 3,
        lifecycle: "trashed".into(),
        held_by: Some(source),
        updated_at_ms: 1200,
        room: RoomInfo {
            workspace_id: home.as_uuid(),
            lead_bot: Some(bot.id.as_uuid()),
            last_active_bot: None,
            hop_count: 0,
            hop_limit: 4,
            paused_reason: None,
            pause_target: None,
            queue_target: None,
            participants: vec![ReferenceParticipant {
                bot_id: bot.id.as_uuid(),
                name: "Scout".into(),
                avatar: Some(1),
                active: true,
                deleted: false,
            }],
        },
    };
    // Open a Room tab beside the document tab.
    let before_tabs = v.tabs().len();
    let mut room_bot = bot.clone();
    room_bot.main_chat = room_id;
    let (_room_cmds, _room_answers, _) = push_bot_tab(&mut v, &room_bot);
    assert_eq!(v.tabs().len(), before_tabs + 1);
    assert!(matches!(
        &v.tabs().active_tab().view,
        TabView::Bot(b) if b.chat_id() == room_id
    ));

    // Trashing closes the open Room tab and raises an Undo toast.
    v.close_trashed_room(room_id, source, "Sprint Room".into());
    assert_eq!(v.tabs().len(), before_tabs, "open room tab must close");
    let (toast, payload) = v.toast.as_ref().expect("undo toast");
    assert_eq!(
        toast.message(),
        "Moved \u{201C}Sprint Room\u{201D} to Trash"
    );
    assert_eq!(toast.action(), Some("Undo"));
    assert_eq!(
        *payload,
        crate::mainview::ToastPayload::RestoreRoom {
            thread: room_id,
            source,
            name: "Sprint Room".into(),
        }
    );

    // Undo via Ctrl+Z restores the room through BotTrash.
    let (link, commands, answers) = BotsLink::test_pair();
    v.bot_trash = crate::bots::trash::BotTrash::with_link(link);
    v.bot_trash.set_workspace(Some(home));
    assert!(v.undo_key_takes_back_a_trash(
        &winit::keyboard::Key::Character("z".into()),
        koru_keys::PRIMARY
    ));
    assert!(v.toast.is_none());
    let Command::TrashedChats { seq, workspace: ws } = commands.try_recv().unwrap() else {
        panic!("expected TrashedChats lookup for toast undo");
    };
    answers
        .send(Answer::TrashedChats {
            seq,
            workspace: ws,
            result: Ok(crate::bots::link::TrashedListing::with_rooms(
                vec![],
                vec![room.clone()],
            )),
        })
        .unwrap();
    assert!(v.bot_trash.maintain());
    let Command::WriteRoom { command, .. } = commands.try_recv().unwrap() else {
        panic!("expected RestoreRoom on undo");
    };
    assert!(matches!(
        *command,
        koru_api_client::bot_threads::Command::RestoreRoom {
            thread,
            revision: 3,
            source: s,
            ..
        } if thread == room_id && s == source
    ));

    // Trashed rooms appear directly in TrashView by default, and Trash header menu has no Rooms toggle.
    let mut trash_view = crate::trash::TrashView::new();
    v.bot_trash.listed_rooms_for_test(vec![room]);
    trash_view.set_bots(v.bot_trash.rows());
    trash_view.catch_up(&workspace.ws);
    assert!(!trash_view.is_empty());
    let (bots, rest) = trash_view.split_bots(vec![koru_core::NodeId::from_uuid(room_id.as_uuid())]);
    assert_eq!(bots, vec![crate::bots::trash::BotSubject::Room(room_id)]);
    assert!(rest.is_empty());

    let (_, header_items) = crate::trash::header_menu_at();
    assert!(!header_items.contains(&MenuAction::BotRooms));
    assert!(header_items.contains(&MenuAction::EmptyTrash));
}
