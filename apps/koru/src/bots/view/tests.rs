// SPDX-License-Identifier: MPL-2.0

use std::sync::mpsc::{Receiver, SyncSender};

use super::*;
use crate::bots::tests::bot;

impl BotView {
    pub(crate) fn conversation_started(&self) -> bool {
        self.started_chat
    }
}

#[test]
fn assignment_header_keyboard_pointer_accessibility_and_narrow_bounds_share_one_layout() {
    use super::assignment::{BUTTONS, Header, NOTICE, Request};
    use koru_workspace_host::runpill::AssignmentPill;
    let thread = ChatId::new();
    let mut f = listed(&[(thread, koru_ai_core::bots::BotChatPurpose::Additional)]);
    assert!(f.view.show_conversation(thread));
    let source = AssignmentPill {
        remove: None,
        thread: thread.as_uuid(),
        workspace: koru_core::WorkspaceId::new(),
        document: koru_core::DocumentId::new(),
        node: koru_core::NodeId::new(),
        label: "@Scout".into(),
    };
    let [open, repair, retry] = BUTTONS;
    assert!(!f.view.set_assignment_header(None));
    assert!(f.view.assignment.is_none());
    for lang in Lang::ALL {
        f.view.lang = lang;
        f.view.set_viewport(320.0, 480.0);
        let mut header = Header {
            thread,
            title: "Research this · البحث في هذا الموضوع".into(),
            notice: Some(Words::AssignmentOriginUnlinked),
            source: Some(source.clone()),
            repair: true,
            retry: Some((
                koru_ai_core::bots::references::ReferenceStatus::Stopped,
                uuid::Uuid::new_v4(),
            )),
        };
        assert!(f.view.set_assignment_header(Some(header.clone())));
        let allocation = std::ptr::from_ref(f.view.assignment.as_deref().unwrap());
        assert!(std::sync::Arc::ptr_eq(
            &header.title,
            &f.view.assignment_title(&header.title),
        ));
        assert!(!f.view.set_assignment_header(Some(header.clone())));
        let controls = f.view.controls();
        for key in [NOTICE, repair, retry] {
            let control = controls
                .iter()
                .find(|c| c.key == key)
                .expect("accessible header");
            assert!(!control.label.is_empty());
            let rect = control.rect;
            assert!(
                rect.w > 0.0 && rect.h > 0.0 && rect.x >= 0.0 && rect.x + rect.w <= 320.5,
                "{lang:?} {key:?} {rect:?}"
            );
            f.view.with_frame(|_, frame| {
                assert_eq!(frame.node(key).unwrap().rect, rect);
                assert!(f.view.conversation_area(frame).y >= rect.y + rect.h - 0.5);
            });
        }
        // The name chip now precedes the repair actions. Keep keyboard
        // access to both the picker and repair in visual order.
        assert!(f.view.focus_header());
        assert_eq!(f.view.focus, Some(list::CONVERSATIONS_BUTTON));
        assert_eq!(
            f.view.region_key(
                &named(winit::keyboard::NamedKey::Tab),
                None,
                ModifiersState::empty()
            ),
            Some(true)
        );
        assert_eq!(f.view.focus, Some(repair));
        assert_eq!(
            f.view.region_key(
                &named(winit::keyboard::NamedKey::Enter),
                None,
                ModifiersState::empty()
            ),
            Some(true)
        );
        assert!(
            matches!(f.view.take_assignment_request(), Some(Request::Repair(pill)) if pill == source)
        );
        header.notice = None;
        header.repair = false;
        assert!(f.view.set_assignment_header(Some(header)));
        assert_eq!(
            allocation,
            std::ptr::from_ref(f.view.assignment.as_deref().unwrap())
        );
        assert!(f.view.focus.is_none());
        let rect = f.view.with_frame(|_, frame| frame.node(open).unwrap().rect);
        assert_eq!(
            f.view
                .region_press(rect.x + rect.w / 2.0, rect.y + rect.h / 2.0),
            Some(true)
        );
        assert!(
            matches!(f.view.take_assignment_request(), Some(Request::Open(pill)) if pill == source)
        );
    }
}

struct Fixture {
    view: BotView,
    commands: Receiver<Command>,
    answers: SyncSender<Answer>,
    bot: Bot,
}

#[cfg(all(windows, feature = "cloud-bot-preview"))]
#[test]
fn cloud_setup_requires_a_new_owner_read_after_a_cached_tab() {
    let mut f = fixture();
    f.view.know_bot_for_test(f.bot.clone());
    f.view.refresh_for_cloud_setup();
    assert!(f.view.cloud_selection().is_none());
    f.view.shown_pass(None);
    let seq = f.asked();
    assert!(f.view.cloud_selection().is_none());
    let mut updated = f.bot.clone();
    updated.revision += 1;
    updated.config.model.requested_model = "updated".into();
    f.answer(seq, f.bot.id, Ok(updated.clone()));
    assert_eq!(f.view.cloud_selection().unwrap().unwrap(), &updated);
    f.view.refresh_for_cloud_setup();
    assert!(f.view.cloud_selection().is_none());
}

#[test]
fn an_authoritatively_idle_open_chat_clears_its_old_activity_mark() {
    use koru_chats_ui::ChatStatus;
    let mut f = listed(&[]);
    let chat = f.bot.main_chat;
    let other = ChatId::new();
    let activity = std::collections::HashMap::from([
        (chat, ChatStatus::Working),
        (other, ChatStatus::Working),
    ]);
    f.view.set_activity(&activity);
    assert_eq!(
        f.view.conversations.surface.status(chat),
        ChatStatus::Working
    );
    f.view.conversation_mut().unwrap().pretend_read(chat);
    assert!(f.view.set_activity(&activity));
    assert_eq!(f.view.conversations.surface.status(chat), ChatStatus::Idle);
    assert_eq!(
        f.view.conversations.surface.status(other),
        ChatStatus::Working
    );
}

/// A restored Bot tab over a link the test answers, not shown.
fn fixture() -> Fixture {
    let (link, commands, answers) = BotsLink::test_pair();
    let bot = bot(BotId::mint(), WorkspaceId::new(), "Scout", true);
    let mut view = BotView::with_link(bot.id, bot.main_chat, link);
    view.set_viewport(640.0, 480.0);
    Fixture {
        view,
        commands,
        answers,
        bot,
    }
}

impl Fixture {
    /// The one Read the tab just sent: its sequence number.
    /// Its conversation list's reads (S8) are the list's, and are skipped.
    fn asked(&self) -> u64 {
        loop {
            match self.commands.try_recv().expect("a request was sent") {
                #[cfg(all(windows, feature = "cloud-bot-preview"))]
                Command::Profile { .. } => continue,
                Command::Read { seq, bot } => {
                    assert_eq!(bot, self.bot.id, "about this tab's Bot");
                    return seq;
                }
                Command::ListChats { .. }
                | Command::ReadLibrary { .. }
                | Command::Artifacts { .. } => continue,
                Command::List { .. }
                | Command::Room { .. }
                | Command::Seen { .. }
                | Command::CreateRoutine { .. }
                | Command::RoutineStartup { .. }
                | Command::RoutineImportanceSupport { .. }
                | Command::NativeRoutineControl { .. }
                | Command::RoutineControl { .. }
                | Command::ReadRoutines { .. }
                | Command::ReadRoutineDetail { .. }
                | Command::RoutineLabel { .. }
                | Command::Write { .. }
                | Command::Label { .. }
                | Command::TabAppearances { .. }
                | Command::Activity { .. }
                | Command::TeamPause { .. }
                | Command::SetTeamPause { .. }
                | Command::Lifecycle { .. }
                | Command::TrashedChats { .. }
                | Command::WriteRoom { .. }
                | Command::ReadBulkRoutines { .. }
                | Command::ReadPodRoutines { .. }
                | Command::SetBotsRoutinesEnabled { .. } => {
                    panic!("a Bot tab only reads its Bot here")
                }
            }
        }
    }

    /// The list read the tab just sent (S8): its sequence number.
    fn listed(&self) -> u64 {
        loop {
            match self.commands.try_recv().expect("a list read was sent") {
                Command::ListChats { seq, bot, .. } => {
                    assert_eq!(bot, self.bot.id, "about this tab's Bot");
                    return seq;
                }
                _ => continue,
            }
        }
    }

    fn answer(&mut self, seq: u64, bot: BotId, result: Result<Bot, Failure>) -> bool {
        self.answers
            .send(Answer::Read { seq, bot, result })
            .expect("the tab's end is open");
        let changed = self.view.poll();
        self.publishable("after the Bot's read");
        changed
    }

    /// The tab's published tree is one AccessKit can take: no node twice
    /// (`crate::bots::tests::assert_publishable`).
    fn publishable(&self, stage: &str) {
        crate::bots::tests::assert_bot_tab_publishable(stage, &self.view);
    }
}

/// **A Bot tab behind another sends zero commands and does zero layouts.**
/// Sizing it, asking its deadline and its maintenance — everything the
/// window does to a tab it is not showing — costs nothing; the first
/// showing asks once.
#[test]
fn a_hidden_bot_tab_sends_zero_commands_and_does_zero_layouts() {
    let mut f = fixture();
    f.view.set_viewport(800.0, 600.0);
    assert_eq!(f.view.maintenance_deadline(), None);
    let mut ws = koru_core::schema::WorkspaceDoc::create(koru_core::WorkspaceId::new(), "t")
        .expect("a document");
    assert!(!View::maintain(
        &mut f.view,
        &mut ws,
        std::time::Instant::now()
    ));
    assert_eq!(f.view.work(), Work::default());
    assert!(f.commands.try_recv().is_err(), "nothing was asked");
    assert_eq!(f.view.load(), Load::Cold);
    assert!(f.view.conversation().is_none(), "no conversation started");

    assert!(f.view.shown_pass(None), "shown: it asks");
    f.asked();
    assert_eq!(f.view.work().commands, 1);
    assert_eq!(f.view.load(), Load::Loading);
    assert!(!f.view.shown_pass(None), "and only once");
    assert!(f.commands.try_recv().is_err());
}

/// **A stale Bot read is ignored**: an answer to an older request, or about
/// another Bot, never replaces what the tab knows. The latest answer binds
/// the conversation to the Bot's home and agent; a later failure keeps what
/// was shown and says the service is not answering over it.
#[test]
fn a_stale_bot_read_is_ignored_and_a_failed_one_keeps_what_was_shown() {
    let mut f = fixture();
    assert!(f.view.shown_pass(None));
    let seq = f.asked();

    let mut renamed = f.bot.clone();
    renamed.config.name = "Old name".into();
    assert!(!f.answer(seq.wrapping_sub(1), f.bot.id, Ok(renamed)));
    assert!(!f.answer(seq, BotId::mint(), Ok(f.bot.clone())));
    assert!(
        f.view.facts().is_none(),
        "neither was this request's answer"
    );

    assert!(f.answer(seq, f.bot.id, Ok(f.bot.clone())));
    assert_eq!(f.view.load(), Load::Ready);
    assert_eq!(f.view.label(), "Scout");
    let owned = f
        .view
        .conversation()
        .and_then(AiChatView::owned_conversation)
        .expect("bound to the Bot");
    assert_eq!(owned.chat, f.bot.main_chat);
    assert_eq!(owned.destination, f.bot.home_workspace);
    assert_eq!(owned.provider, f.bot.config.model.provider);
    assert_eq!(owned.offers, BOT_OFFERS);
    assert_eq!(owned.refusals, BOT_REFUSALS, "the Bot's words, handed in");

    // Asked again; the answer is a failure.
    assert!(f.view.ask());
    let again = f.asked();
    assert!(f.answer(again, f.bot.id, Err(Failure::lost())));
    assert_eq!(f.view.load(), Load::Unavailable);
    assert_eq!(
        f.view.facts().map(|facts| facts.name.as_str()),
        Some("Scout"),
        "a failed read keeps what was shown"
    );
    assert!(f.view.conversation().is_some(), "and the conversation");
}

/// **A Bot tab restored at startup reads its Bot again while the window is
/// not yet vouched for**, says it is loading meanwhile — never *Koru AI
/// isn't answering* — and lists its conversations once it has its Bot.
/// Past the bounded while it says the window has no access. The refusal is the real link's: the AI worker's
/// `authorize` answering `forbidden` to a caller with no `bots.manage`
/// (`Failure::unvouched_refusal`, `link.rs`'s `Failure::of`).
#[test]
fn a_restored_tab_reads_its_bot_again_until_the_window_is_vouched_for() {
    let mut f = fixture();
    assert!(f.view.shown_pass(None));
    let seq = f.asked();
    f.answer(seq, f.bot.id, Err(Failure::unvouched_refusal()));
    assert_eq!(
        f.view.load(),
        Load::Loading,
        "Koru AI answered: still loading"
    );
    assert_eq!(f.view.notice(), Some(Words::BotsBotLoading));
    let due = f.view.bot_read_next.expect("asked again on the clock");
    f.view.bot_read_next = Some(due.min(std::time::Instant::now()));
    f.view.shown_pass(None);
    let again = f.asked();
    assert!(again > seq, "without being hidden and shown again");
    f.answer(again, f.bot.id, Ok(f.bot.clone()));
    assert_eq!(f.view.load(), Load::Ready);
    assert_eq!(f.view.notice(), None);
    f.view.shown_pass(None);
    f.listed();

    // Refused for longer than a starting Koru takes: said as no access.
    let mut f = fixture();
    f.view.shown_pass(None);
    let seq = f.asked();
    f.answer(seq, f.bot.id, Err(Failure::unvouched_refusal()));
    f.view
        .vouching
        .age_for_test(crate::bots::link::UNVOUCHED_LIMIT);
    f.view.bot_read_next = Some(std::time::Instant::now());
    f.view.shown_pass(None);
    let seq = f.asked();
    f.answer(seq, f.bot.id, Err(Failure::unvouched_refusal()));
    assert_eq!(f.view.load(), Load::Denied);
    assert_eq!(f.view.notice(), Some(Words::BotsBotNoAccess));
    assert_eq!(f.view.bot_read_next, None, "no more asking");
}

/// **The Bot's refusal words are the Bot adapter's data**, handed to the
/// shared chat when its conversation is bound (the standalone-component
/// rule: the chat crate knows no Bot code). Each lifecycle hold and the
/// settling change reads as the sentence the settings say for it, in every
/// language.
#[test]
fn the_bots_refusal_words_are_handed_to_the_chat_and_match_the_settings() {
    let codes: Vec<&str> = BOT_REFUSALS.iter().map(|(code, _)| *code).collect();
    assert_eq!(
        codes,
        [
            "bot_archived",
            "bot_conversation_trashed",
            "bot_trashed",
            "bot_lifecycle_pending",
            "bot_operation_pending",
            // Added to `BOT_REFUSALS` with the Routine retry refusal
            // (4443d0a0); this list was not, and the test was red since.
            "routine_retry_unsupported",
            // Every Bot is paused (M8): a message to an idle Bot.
            "team_paused"
        ]
    );
    for (code, words) in BOT_REFUSALS {
        assert_eq!(crate::bots::settings::refusal_words(code), *words, "{code}");
        for lang in Lang::ALL {
            assert!(!t(lang, *words).trim().is_empty(), "{code} {lang:?}");
        }
    }
}

#[test]
fn the_chat_keeps_loading_notices_then_exposes_one_name_chip() {
    let mut f = fixture();
    f.view.shown_pass(None);
    assert_eq!(
        f.view
            .header_lines()
            .iter()
            .map(|line| line.2.as_str())
            .collect::<Vec<_>>(),
        vec![t(f.view.lang, Words::BotsBotLoading)]
    );
    let seq = f.asked();
    f.answer(seq, f.bot.id, Ok(f.bot.clone()));
    assert!(f.view.header_lines().is_empty());
    f.view.with_frame(|_, frame| {
        for key in [
            NAME,
            PAUSED,
            MAIN_MARK,
            SAVES,
            LIMIT,
            region::SETTINGS_BUTTON,
            actions::ACTIONS_BUTTON,
        ] {
            assert!(!frame.contains(key), "removed header control {key:?}");
        }
        assert!(frame.node(HEADER).unwrap().rect.h > 0.0);
        assert!(frame.contains(list::CONVERSATIONS_BUTTON));
        assert!(frame.contains(CONVERSATION));
    });
}

#[test]
fn the_chat_uses_the_full_width_below_the_name_chip_until_opened() {
    let mut f = listed(&[]);
    for width in [320.0, 628.0, 1000.0] {
        f.view.set_viewport(width, 600.0);
        f.view.with_frame(|_, frame| {
            let chat = f.view.conversation_area(frame);
            assert!(
                chat.x.abs() < 0.5 && chat.y >= frame.node(HEADER).unwrap().rect.h - 0.5,
                "{chat:?}"
            );
            assert!((chat.w - width).abs() < 0.5, "{chat:?}");
            assert!(!frame.contains(list::CONVERSATIONS));
            assert!(frame.contains(list::CONVERSATIONS_BUTTON));
        });
    }
}

#[test]
fn name_chip_uses_the_active_chat_for_the_panel_and_its_menu_in_both_directions() {
    let _theme = crate::tests::lock_theme();
    for lang in Lang::ALL {
        for width in [320., 1100.] {
            let mut f = listed(&[]);
            f.view.lang = lang;
            f.view.facts.as_mut().unwrap().name = "Long اسم 長い ".repeat(24);
            f.view.set_viewport(width, 600.);
            let chip = f
                .view
                .with_frame(|_, frame| frame.node(list::CONVERSATIONS_BUTTON).unwrap().rect);
            assert!(
                chip.w > 0. && chip.x >= -0.5 && chip.x + chip.w <= width + 0.5,
                "{lang:?} {width} {chip:?}"
            );
            assert!(f.press(list::CONVERSATIONS_BUTTON));
            assert!(f.view.take_chat_context());
            assert!(!f.view.take_chat_context());
            assert_eq!(f.view.focus(), Some(list::CONVERSATIONS_BUTTON));
            assert!(!f.view.list_covers());
            let (x, y) = chip.centre();
            assert!(f.view.context_menu(x, y));
            assert_eq!(f.view.take_chat_menu().unwrap().0, f.bot.main_chat);
        }
    }
}

/// **A Bot's conversation offers local path references and nothing else
/// the owner refuses.** The Bot owner delivers a file or folder attached by
/// its path as an ordinary chat's (QUESTIONS O30), so the tab admits that
/// choice, and rename, as an AI chat's (the owner's decision); pin,
/// privacy, the chat's own working folder and its workspace access stay
/// absent. What each offer does to the surface — the
/// `+` menu's *Add folder*, the stored-or-reference choice for a file — is
/// pinned beside the seam in `koru-ai-ui`'s `owned/tests.rs`.
#[test]
fn a_bot_tab_offers_path_references_and_nothing_else_the_owner_refuses() {
    let bot = bot(BotId::mint(), WorkspaceId::new(), "Scout", false);
    let roster = crate::bots::roster::RosterBot::from(bot);
    let view = BotView::opened(&roster);
    let offers = view
        .conversation()
        .and_then(AiChatView::owned_conversation)
        .expect("bound to the Bot")
        .offers;
    assert!(offers.path_references, "the reference choice is offered");
    assert_eq!(
        offers,
        koru_ai_ui::OwnedOffers {
            path_references: true,
            rename: true,
            handoff: true,
            ..koru_ai_ui::OwnedOffers::default()
        },
        "and nothing else beyond the conversation"
    );
}

#[test]
fn an_archived_bot_retains_its_recovery_notice_without_the_identity_header() {
    let mut f = fixture();
    f.view.shown_pass(None);
    let seq = f.asked();
    let mut archived = f.bot.clone();
    archived.lifecycle = BotLifecycle::Archived;
    f.answer(seq, f.bot.id, Ok(archived));
    assert!(f.view.facts().is_some_and(|facts| facts.archived));
    let keys: Vec<_> = f
        .view
        .header_lines()
        .into_iter()
        .map(|line| line.0)
        .collect();
    assert_eq!(keys, [actions::LIFECYCLE_NOTICE]);
}

/// Every language names the header's words.
#[test]
fn the_header_words_exist_in_every_language() {
    for lang in Lang::ALL {
        for key in [
            Words::BotsTabUnnamed,
            Words::BotsBotLoading,
            Words::BotsBotUnavailable,
            Words::BotsSavesTo,
            Words::BotsHomeOnly,
            Words::BotsHomeWorkspace,
        ] {
            assert!(!t(lang, key).trim().is_empty(), "{lang:?} {key:?}");
        }
        assert!(t(lang, Words::BotsSavesTo).contains("{}"), "{lang:?}");
    }
}

// ------------------------------------------------------------ settings (S5)

use super::region::*;
use koru_ai_core::bots::{BotAccess, BotCommand, BotOperation, BotOperationKind};
use koru_ai_core::bots::{BotOperationStatus, BotPage, BotRequestId, BotResponse};

impl Fixture {
    /// Shown, answered with the Bot, and its settings open.
    fn opened(bot: Bot) -> Self {
        let mut f = fixture();
        f.bot = bot;
        f.view.bot = Some(f.bot.id);
        f.view.chat = f.bot.main_chat;
        f.view.shown_pass(None);
        let seq = f.asked();
        f.answer(seq, f.bot.id, Ok(f.bot.clone()));
        f.view.set_home_name(Some("Research".into()));
        // Tall enough that every card shows without scrolling: a press is
        // only a press where the region's viewport shows the control.
        f.view.set_viewport(800.0, 1600.0);
        f.view.set_settings_open(true);
        f.publishable("settings open");
        f
    }

    /// The one settings change the tab just sent.
    fn wrote(&self) -> (BotRequestId, BotCommand) {
        loop {
            match self.commands.try_recv().expect("a change was sent") {
                Command::Write {
                    bot,
                    request,
                    command,
                } => {
                    assert_eq!(bot, self.bot.id);
                    return (request, *command);
                }
                // The conversation list's own reads (S8), and the reads a
                // lifecycle answer leaves owed (S14): not writes.
                Command::ListChats { .. }
                | Command::Read { .. }
                | Command::ReadLibrary { .. }
                | Command::Lifecycle { .. } => {
                    continue;
                }
                _ => panic!("not a write"),
            }
        }
    }

    fn reply(&mut self, request: BotRequestId, result: Result<BotResponse, Failure>) {
        self.answers
            .send(Answer::Wrote {
                bot: self.bot.id,
                request,
                result,
            })
            .expect("the tab's end is open");
        self.view.poll();
        // Every answer the tests drive leaves a tree AccessKit can take.
        self.publishable("after an owner's answer");
    }

    fn keys(&self) -> Vec<Key> {
        self.view
            .with_frame(|_, frame| frame.nodes.iter().filter_map(|node| node.key).collect())
    }

    fn press(&mut self, key: Key) -> bool {
        let rect = self
            .view
            .with_frame(|_, frame| frame.node(key).map(|node| node.rect))
            .expect("the control is shown");
        let mut ws = koru_core::schema::WorkspaceDoc::create(koru_core::WorkspaceId::new(), "t")
            .expect("a document");
        let pressed = View::mouse_down(
            &mut self.view,
            &mut ws,
            rect.x + rect.w * 0.5,
            rect.y + rect.h * 0.5,
            false,
        );
        self.publishable("after a press");
        pressed
    }
}

fn unpaused() -> Bot {
    bot(BotId::mint(), WorkspaceId::new(), "Scout", false)
}

fn pending(
    request: BotRequestId,
    bot: &Bot,
    kind: BotOperationKind,
    status: BotOperationStatus,
) -> BotResponse {
    BotResponse::Operation {
        operation: BotOperation {
            request_id: request,
            bot_id: bot.id,
            kind,
            run_id: None,
            status,
        },
    }
}

/// **The settings region is an element tree whose rows nest under their
/// card**: every row's element has a card among its ancestors and lies
/// inside it, every card lies inside the region, and the region sits below
/// the header in the conversation's place.
#[test]
fn settings_pages_share_a_fixed_footer_and_hide_inactive_controls() {
    let mut f = Fixture::opened(unpaused());
    for (tab, visible, rows) in [
        (
            GENERAL,
            ABOUT_CARD,
            &["Bot name row", "Bot avatar choices"][..],
        ),
        (
            LIBRARY,
            super::library::CARD,
            &["Library standing role", "Knowledge heading"][..],
        ),
        (
            ACCESS,
            ACCESS_CARD,
            &["Bot access row", "Bot may ask row"][..],
        ),
    ] {
        assert!(f.press(tab));
        f.view.with_frame(|_, frame| {
            let viewport = frame.node(SETTINGS).unwrap().rect;
            let footer = frame.rect_of("Settings footer").unwrap();
            assert!(
                viewport.y + viewport.h <= footer.y + 0.5,
                "{viewport:?} {footer:?}"
            );
            assert!(frame.node(CONVERSATION).is_none());
            assert!(frame.node(tab).unwrap().selected == Some(true));
            for card in [ABOUT_CARD, super::library::CARD, ACCESS_CARD] {
                assert_eq!(frame.contains(card), card == visible);
            }
            let panel = frame.node(visible).unwrap().rect;
            for name in rows {
                let row = frame.rect_of(name).unwrap();
                assert!(
                    row.x >= panel.x - 0.5
                        && row.x + row.w <= panel.x + panel.w + 0.5
                        && row.y >= panel.y - 0.5
                        && row.y + row.h <= panel.y + panel.h + 0.5,
                    "{name} {row:?} {panel:?}"
                );
            }
            assert!(frame.diagnostics.is_empty(), "{:?}", frame.diagnostics);
        });
    }
}

#[test]
fn avatar_confirmation_is_a_draft_and_discard_only_affects_the_current_page() {
    let mut f = Fixture::opened(unpaused());
    let original = f.view.settings.avatar_shown();
    let other = (original + 1) % 6;
    assert!(f.press(CHANGE_AVATAR));
    assert!(!f.keys().contains(&NAME_FIELD));
    assert!(f.press(region::identity_face_key(other)));
    assert_eq!(f.view.settings.avatar_shown(), original);
    assert!(key(
        &mut f.view,
        named(winit::keyboard::NamedKey::Escape),
        None
    ));
    assert_eq!(f.view.settings.avatar_shown(), original);
    assert!(f.press(CHANGE_AVATAR));
    assert!(f.press(new_bot::OTHERS));
    assert!(f.press(new_bot::STYLE));
    assert!(key(
        &mut f.view,
        named(winit::keyboard::NamedKey::Escape),
        None
    ));
    assert!(f.keys().contains(&USE_AVATAR));
    assert!(!f.keys().contains(&Key::model(2, "avatar-style")));
    assert!(f.press(new_bot::STYLE));
    assert!(f.press(Key::model(2, "avatar-style")));
    let styled = new_bot::SET * 2;
    assert!(f.press(region::identity_face_key(styled)));
    assert!(f.press(USE_AVATAR));
    assert_eq!(f.view.settings.avatar_shown(), styled);
    assert!(f.press(ACCESS));
    assert!(f.press(MAY_ASK));
    assert!(f.press(GENERAL));
    assert!(f.press(DISCARD));
    assert_eq!(f.view.settings.avatar_shown(), original);
    assert!(f.view.settings.access_edited());
    assert!(f.press(ACCESS));
    assert!(f.press(DISCARD));
    assert!(!f.view.settings.access_edited());
    assert!(f.commands.try_recv().is_err());
}

#[test]
fn the_access_choice_has_exactly_two_segments_and_a_press_drafts_it() {
    let mut f = Fixture::opened(unpaused());
    assert!(f.press(ACCESS));
    let choice = f
        .view
        .controls()
        .into_iter()
        .flat_map(|control| control.children)
        .find(|control| control.key == ACCESS_CARD)
        .and_then(|card| card.children.into_iter().find(|c| c.key == ACCESS_CHOICE))
        .expect("the choice is published in the access card");
    assert_eq!(choice.children.len(), 2, "exactly two choices");
    assert!(choice.children.iter().all(|c| c.role == ControlRole::Radio));
    assert_eq!(
        choice
            .children
            .iter()
            .map(|c| c.selected)
            .collect::<Vec<_>>(),
        [Some(true), Some(false)]
    );
    let workspace = choice.children[1].rect;
    let mut ws = koru_core::schema::WorkspaceDoc::create(koru_core::WorkspaceId::new(), "t")
        .expect("a document");
    assert!(View::mouse_down(
        &mut f.view,
        &mut ws,
        workspace.x + workspace.w * 0.5,
        workspace.y + workspace.h * 0.5,
        false
    ));
    assert_eq!(f.view.settings().access_shown(), BotAccess::Workspace);
    assert!(f.commands.try_recv().is_err(), "nothing sent until Save");
}

/// **An assistive technology cannot act on the access choice while a save
/// of it is on its way** (the second review's item 11): the choice is drawn
/// held still, and a click on either of its segments is refused before any
/// path acts — as a press would be.
#[test]
fn an_assistive_click_on_an_access_segment_does_nothing_while_its_save_is_on_its_way() {
    let mut f = Fixture::opened(unpaused());
    assert!(f.press(ACCESS));
    f.view.perform(Act::Choose(BotAccess::Workspace));
    assert!(f.press(SAVE_ACCESS));
    let _ = f.wrote();
    assert!(
        f.view
            .with_frame(|_, frame| frame.node(ACCESS_CHOICE).is_some_and(|node| node.disabled)),
        "held still while saving"
    );
    for segment in ACCESS_SEGMENTS {
        assert!(
            !f.view.accessibility_action(segment, true),
            "{segment:?}: refused"
        );
    }
    assert_eq!(f.view.settings().access_shown(), BotAccess::Workspace);
    assert!(f.commands.try_recv().is_err(), "nothing else was sent");
}

/// **Pending states**: access, pause and the folder each show their pending
/// line in place of their control until the owner answers, and nothing is
/// shown as done before it does.
#[test]
fn access_pause_and_folder_show_pending_until_the_owner_answers() {
    let mut f = Fixture::opened(unpaused());
    assert!(f.press(ACCESS));
    f.view.perform(Act::Choose(BotAccess::Workspace));
    assert!(f.press(SAVE_ACCESS));
    let (access, _) = f.wrote();
    assert!(f.keys().contains(&ACCESS_PENDING));
    assert!(!f.keys().contains(&SAVE_ACCESS));

    assert!(f.press(PAUSE));
    let (pause, sent) = f.wrote();
    assert!(matches!(sent, BotCommand::Pause { .. }));
    assert!(f.keys().contains(&PAUSE_PENDING) && !f.keys().contains(&PAUSE));
    let bot = f.bot.clone();
    f.reply(
        pause,
        Ok(pending(
            pause,
            &bot,
            BotOperationKind::Pause,
            BotOperationStatus::Pending,
        )),
    );
    assert!(f.keys().contains(&PAUSE_PENDING), "still pending");
    assert!(
        f.view.facts().is_some_and(|facts| !facts.paused),
        "the header follows the owner, not the press"
    );

    let folder = if cfg!(windows) {
        "D:\\bots\\scout"
    } else {
        "/bots/scout"
    };
    assert!(f.view.folder_chosen(std::path::Path::new(folder)));
    let (moved, _) = f.wrote();
    assert!(f.press(GENERAL));
    assert!(f.keys().contains(&FOLDER_PENDING) && !f.keys().contains(&CHANGE_FOLDER));

    f.reply(
        access,
        Ok(pending(
            access,
            &bot,
            BotOperationKind::UpdateAccess,
            BotOperationStatus::Accepted,
        )),
    );
    assert!(f.press(ACCESS));
    assert!(!f.keys().contains(&ACCESS_PENDING));
    assert!(f.press(GENERAL));
    let mut answered = bot.clone();
    answered.config.working_folder = folder.to_owned();
    answered.revision += 1;
    f.reply(moved, Ok(BotResponse::Bot { bot: answered }));
    assert!(f.keys().contains(&CHANGE_FOLDER), "changeable again");
}

/// **Change… moves a Bot whose folder is fixed** (2026-12-01: "add support
/// for moving bots to a new folder"): with a first task's lock begun or the
/// folder frozen, *Change…* stays, the card says that changing it moves the
/// Bot's files, and choosing opens the folder dialog on the Bot's folder.
/// Before that, *Change…* just chooses, and says nothing about moving.
#[test]
fn change_folder_moves_a_bot_whose_folder_is_fixed() {
    for (lock, frozen) in [(Some(BotRequestId::mint()), None), (None, Some(1))] {
        let mut locked = unpaused();
        locked.folder_lock_request = lock;
        locked.folder_frozen_at_ms = frozen;
        let folder = std::path::PathBuf::from(&locked.config.working_folder);
        let mut f = Fixture::opened(locked);
        let keys = f.keys();
        assert!(keys.contains(&CHANGE_FOLDER));
        assert!(keys.contains(&super::region::FOLDER_MOVE_HINT));
        assert!(!keys.contains(&FOLDER_FIXED));
        assert!(f.view.perform(Act::ChangeFolder));
        assert_eq!(f.view.take_folder_request(), Some(Some(folder)));
    }
    let mut f = Fixture::opened(unpaused());
    assert!(f.keys().contains(&CHANGE_FOLDER));
    assert!(!f.keys().contains(&super::region::FOLDER_MOVE_HINT));
    assert!(f.view.take_folder_request().is_none());
}

#[test]
fn only_a_visible_cloud_routine_list_rereads_on_chat_arrival() {
    let mut f = fixture();
    let bot = f.bot.id;
    f.view.routines.show(Some(bot), true);
    let Some(Command::ReadRoutines { seq, .. }) = f.view.routines.read() else {
        panic!("initial read")
    };
    assert!(!f.view.cloud_chat_arrived(), "local tools signal changes");
    f.view.set_cloud_placed(true);
    assert!(f.view.cloud_chat_arrived());
    assert!(f.view.cloud_chat_arrived());
    assert!(f.view.routines.read().is_none(), "still in flight");
    let page = koru_ai_core::bots::routines::BotRoutineListPage {
        bot_id: bot,
        bot_revision: 1,
        effective_model: koru_ai_core::bots::routines::BotRoutineModelObservation::Configured {
            provider: f.bot.config.model.provider.clone(),
            requested_model: f.bot.config.model.requested_model.clone(),
        },
        items: vec![],
        next_schedule: None,
    };
    assert!(f.view.routines.answer(seq, bot, Ok(page.clone())));
    let Some(Command::ReadRoutines { seq, .. }) = f.view.routines.read() else {
        panic!("the earlier answer cannot satisfy the new read")
    };
    assert!(f.view.routines.answer(seq, bot, Ok(page)));
    assert!(!f.view.routines.loading(), "arrivals coalesced");
    f.view.routines.show(Some(bot), false);
    assert!(!f.view.cloud_chat_arrived());
}

#[test]
fn cloud_permission_is_explicit_and_does_not_edit_local_defaults() {
    let mut bot = unpaused();
    bot.config.model.provider = koru_ai_core::AiProviderId::parse("agent-grok").unwrap();
    let mut f = Fixture::opened(bot);
    let before = f.view.settings.model_shown();
    f.view.set_cloud_placed(true);
    assert!(f.view.cloud_permission_pass());
    assert!(f.view.cloud_permission_pass());
    assert_eq!(f.view.mode_shown().as_deref(), Some("ask"));
    assert!(f.view.open_agent_modes());
    assert!(f.view.choose_agent_mode(1));
    assert!(!f.view.open_agent_modes());
    assert!(f.view.cloud_permission_pass());
    assert!(f.view.mode_chip_row().unwrap().full_access);
    assert!(f.view.open_agent_modes());
    assert!(f.view.choose_agent_mode(0));
    assert!(f.view.cloud_permission_pass());
    assert!(!f.view.mode_chip_row().unwrap().full_access);
    assert!(f.view.set_cloud_placed(false));
    assert!(f.view.settings.model_shown() == before);
    assert!(!f.view.settings.model_edited());
}

#[test]
fn restricted_cloud_runtimes_do_not_offer_grok_account_controls() {
    for name in ["agent-claude", "agent-codex"] {
        let mut bot = unpaused();
        bot.config.model.provider = koru_ai_core::AiProviderId::parse(name).unwrap();
        let mut f = Fixture::opened(bot);
        assert!(f.view.set_cloud_placed(true));
        assert!(!f.view.cloud_permission_pass());
        assert!(!f.keys().contains(&region::MODE_CHIP));
        assert!(!f.keys().contains(&CHANGE_FOLDER));
        assert!(f.view.set_cloud_route(true, true));
        assert!(f.view.cloud_permission_pass());
        assert!(f.view.cloud_permission_pass());
        assert!(f.keys().contains(&region::MODE_CHIP));
        assert_eq!(f.view.mode_shown().as_deref(), Some("ask"));
        assert!(f.view.set_cloud_route(true, false));
        assert!(!f.keys().contains(&region::MODE_CHIP));
    }
}

#[test]
fn cloud_settings_follow_placement_and_reject_late_local_folder_choices() {
    let mut bot = unpaused();
    bot.config.model.provider = koru_ai_core::AiProviderId::parse("agent-grok").unwrap();
    let mut f = Fixture::opened(bot);
    let path = std::path::PathBuf::from(&f.bot.config.working_folder);
    assert!(f.view.perform(Act::ChangeFolder));
    assert!(f.view.set_cloud_placed(true));
    assert!(f.view.take_folder_request().is_none());
    assert!(!f.view.perform(Act::ChangeFolder));
    assert!(!f.view.folder_chosen(&path));
    assert!(!f.view.open_agent_picker());
    assert!(!f.view.open_agent_modes());
    let keys = f.keys();
    assert!(keys.contains(&region::MODE_CHIP));
    assert!(!keys.contains(&CHANGE_FOLDER));
    assert!(!keys.contains(&new_bot::JOIN_WAITLIST));
    assert!(!f.view.focus_order().contains(&CHANGE_FOLDER));
    f.view.with_frame(|_, frame| {
        assert_eq!(frame.node(new_bot::CLOUD).unwrap().selected, Some(true));
        assert_eq!(
            frame.node(new_bot::THIS_DEVICE).unwrap().selected,
            Some(false)
        );
    });
    assert!(f.view.set_cloud_placed(false));
    assert!(f.keys().contains(&CHANGE_FOLDER));
    if new_bot::cloud_available() {
        assert!(!f.keys().contains(&new_bot::JOIN_WAITLIST));
        assert!(f.press(new_bot::CLOUD));
    } else {
        assert!(f.keys().contains(&new_bot::JOIN_WAITLIST));
    }
}

/// **The keyboard comes back where it was after the folder dialog**: Enter
/// on *Change…* asks the window for its dialog, and when the dialog answers
/// the keyboard is still on *Change…* — which shows *Saving…* in its place
/// while the owner applies it, and comes back when it has.
#[test]
fn focus_returns_to_change_after_the_folder_dialog() {
    let mut f = Fixture::opened(unpaused());
    let mut ws = koru_core::schema::WorkspaceDoc::create(koru_core::WorkspaceId::new(), "t")
        .expect("a document");
    while f.view.focus() != Some(CHANGE_FOLDER) {
        assert!(View::key(
            &mut f.view,
            &mut ws,
            &WinitKey::Named(winit::keyboard::NamedKey::Tab),
            None,
            ModifiersState::empty()
        ));
    }
    assert!(View::key(
        &mut f.view,
        &mut ws,
        &WinitKey::Named(winit::keyboard::NamedKey::Enter),
        None,
        ModifiersState::empty()
    ));
    let start = f
        .view
        .take_folder_request()
        .expect("the dialog is asked for");
    assert_eq!(start, Some(PathBuf::from(&f.bot.config.working_folder)));
    let folder = if cfg!(windows) {
        "D:\\bots\\scout"
    } else {
        "/bots/scout"
    };
    assert!(f.view.folder_chosen(std::path::Path::new(folder)));
    assert_eq!(f.view.focus(), Some(CHANGE_FOLDER), "the keyboard stayed");
    let (request, _) = f.wrote();
    let mut answered = f.bot.clone();
    answered.config.working_folder = folder.to_owned();
    f.reply(request, Ok(BotResponse::Bot { bot: answered }));
    assert!(f.view.focus_order().contains(&CHANGE_FOLDER));
    assert_eq!(f.view.focus(), Some(CHANGE_FOLDER));
}

/// **Accessibility names and order**: *Settings* first, then the region as
/// a group named *Settings* holding its cards in reading order, each card
/// named and holding its controls; every control has a name, and the
/// controls a client can press come in the keyboard's order.
#[test]
fn the_controls_publish_names_in_the_keyboards_order() {
    let f = Fixture::opened(unpaused());
    let lang = f.view.lang;
    let roots = f.view.controls();
    assert_eq!(
        roots.len(),
        1,
        "settings is one region, with no duplicate header controls"
    );
    assert_eq!(roots[0].key, PAGE);
    assert_eq!(roots[0].label, t(lang, Words::BotsSettingsTitle));
    assert_eq!(roots[0].children[0].key, SETTINGS_BUTTON);
    assert_eq!(roots[0].children[0].label, "Back to Scout");
    for key in [PAUSE_CARD, ABOUT_CARD, AGENT_CARD, FOLDER_CARD] {
        assert!(
            roots[0]
                .children
                .iter()
                .any(|c| c.key == key && c.role == ControlRole::Group)
        );
    }
    fn walk(controls: &[Control], out: &mut Vec<Control>) {
        for control in controls {
            out.push(control.clone());
            walk(&control.children, out);
        }
    }
    let mut all = Vec::new();
    // Every published control, the ⋯ included.
    walk(&f.view.controls(), &mut all);
    assert!(
        all.iter().all(|c| !c.label.trim().is_empty()),
        "every node is named"
    );
    let field = all
        .iter()
        .find(|c| c.key == NAME_FIELD)
        .expect("the name field");
    assert_eq!(field.role, ControlRole::TextInput);
    assert_eq!(field.value.as_deref(), Some("Scout"));
    let pressable: Vec<Key> = all
        .iter()
        // The access card's *May ask other bots* is a switch (M6).
        .filter(|c| {
            matches!(
                c.role,
                ControlRole::Button | ControlRole::TextInput | ControlRole::Toggle
            ) && !c.disabled
        })
        .map(|c| c.key)
        .collect();
    let order: Vec<Key> = f
        .view
        .focus_order()
        .into_iter()
        .filter(|key| *key != ACCESS_CHOICE)
        .collect();
    assert_eq!(pressable, order, "the tree reads in the keyboard's order");
    for key in [RUNS_ON, RUNTIME_LIMITS] {
        let line = all
            .iter()
            .find(|c| c.key == key)
            .expect("the disclosure is published");
        assert_eq!(line.role, ControlRole::Label);
        assert!(
            line.label.contains("Codex"),
            "names the agent: {}",
            line.label
        );
    }
}

/// **The disclosures name the Bot's own agent, whichever it is**
/// (QUESTIONS O33, withdrawn: any runtime may run a Bot) and say nothing
/// about one runtime being the only one.
#[test]
fn the_disclosures_name_the_bots_own_agent() {
    let mut bot = unpaused();
    bot.config.model.provider = AiProviderId::parse("agent-claude").expect("a provider id");
    let f = Fixture::opened(bot);
    assert_eq!(f.view.agent_name(), "Claude");
    let runs = f
        .view
        .controls()
        .into_iter()
        .flat_map(|control| {
            let mut all = vec![control.clone()];
            all.extend(control.children.iter().cloned());
            all.extend(control.children.iter().flat_map(|c| c.children.clone()));
            all
        })
        .find(|control| control.key == RUNS_ON)
        .expect("the disclosure is published");
    assert!(runs.label.contains("Claude"), "{}", runs.label);
    assert!(!runs.label.contains("Codex"), "{}", runs.label);
}

/// **A hidden tab sends nothing, and reads its Bot exactly once when it is
/// shown again** — even with an operation pending whose poll falls due while
/// it is hidden.
#[test]
fn a_hidden_tab_sends_nothing_and_reads_once_when_shown_again() {
    let mut f = Fixture::opened(unpaused());
    assert!(f.view.perform(Act::TogglePause));
    let (pause, _) = f.wrote();
    let bot = f.bot.clone();
    f.reply(
        pause,
        Ok(pending(
            pause,
            &bot,
            BotOperationKind::Pause,
            BotOperationStatus::Pending,
        )),
    );
    f.view.hidden();
    std::thread::sleep(std::time::Duration::from_millis(300));
    let mut ws = koru_core::schema::WorkspaceDoc::create(koru_core::WorkspaceId::new(), "t")
        .expect("a document");
    View::maintain(&mut f.view, &mut ws, std::time::Instant::now());
    assert!(f.commands.try_recv().is_err(), "a hidden tab sends nothing");

    assert!(f.view.shown_pass(None));
    let mut reads = 0;
    let mut polls = 0;
    while let Ok(command) = f.commands.try_recv() {
        match command {
            Command::Read { .. } => reads += 1,
            Command::Write { command, .. } => {
                assert!(matches!(*command, BotCommand::ReadOperation { .. }));
                polls += 1;
            }
            // The conversation list reads once too (S8).
            Command::ListChats { .. } | Command::ReadLibrary { .. } => {}
            _ => panic!("a tab lists no Bots"),
        }
    }
    assert_eq!(reads, 1, "one read on showing");
    assert_eq!(polls, 1, "and the poll it owed");
    f.view.shown_pass(None);
    assert!(f.commands.try_recv().is_err(), "and only once");
}

/// **Selected pages are added through the shared entity picker and removed
/// by their row's *Remove***: *Add a page…* opens the picker over the home
/// workspace alone, a page picked joins the unsaved access choice and the
/// keyboard comes back to *Add a page…*; *Remove* takes it out again. Neither
/// sends anything before *Save*.
#[test]
fn selected_pages_are_added_through_the_picker_and_removed_by_their_row() {
    use koru_editor::components::entity_picker::{DocumentChoice, WorkspaceChoice};
    let mut f = Fixture::opened(unpaused());
    assert!(f.press(ACCESS));
    assert!(f.view.perform(Act::AddPage));
    assert!(f.view.page_picker_open());
    let home = koru_core::WorkspaceId::from_uuid(f.bot.home_workspace.as_uuid());
    let elsewhere = koru_core::WorkspaceId::new();
    let choice = |id| WorkspaceChoice {
        profile: koru_core::ProfileId::new(),
        profile_name: "Me".into(),
        id,
        name: "W".into(),
    };
    f.view
        .set_picker_context(vec![choice(home), choice(elsewhere)]);
    let document = koru_core::DocumentId::new();
    f.view.set_picker_results(
        vec![DocumentChoice {
            target: koru_editor::trigger::DocumentTarget {
                document,
                node: None,
            },
            title: "Sources".into(),
            breadcrumb: String::new(),
            is_file: false,
            folder: None,
        }],
        false,
    );
    let mut ws = koru_core::schema::WorkspaceDoc::create(koru_core::WorkspaceId::new(), "t")
        .expect("a document");
    assert!(View::key(
        &mut f.view,
        &mut ws,
        &WinitKey::Named(winit::keyboard::NamedKey::Enter),
        None,
        ModifiersState::empty()
    ));
    assert!(!f.view.page_picker_open(), "a pick closes the picker");
    assert_eq!(f.view.focus(), Some(ADD_PAGE), "the keyboard came back");
    let page = BotPage {
        workspace: f.bot.home_workspace,
        document: koru_ai_core::DocumentId::from_uuid(document.as_uuid()),
    };
    assert_eq!(f.view.settings().pages_shown(), &[page.clone()]);
    assert!(f.keys().contains(&remove_key(&page)));
    assert!(f.press(remove_key(&page)));
    assert!(f.view.settings().pages_shown().is_empty());
    assert!(f.commands.try_recv().is_err(), "nothing sent before Save");
}

// ------------------------------------------------- keyboard reach and words

/// A key the tab is given, as the window gives it.
fn key(view: &mut BotView, key: WinitKey, text: Option<&str>) -> bool {
    let mut ws = koru_core::schema::WorkspaceDoc::create(koru_core::WorkspaceId::new(), "t")
        .expect("a document");
    let taken = View::key(view, &mut ws, &key, text, ModifiersState::empty());
    // Settings and popovers opened and closed by the keyboard: every step
    // leaves a tree AccessKit can take.
    crate::bots::tests::assert_bot_tab_publishable("after a key", view);
    taken
}

fn named(named: winit::keyboard::NamedKey) -> WinitKey {
    WinitKey::Named(named)
}

#[test]
fn navigator_settings_back_returns_to_the_chat_without_a_hidden_focus_target() {
    let mut f = listed(&[]);
    assert!(f.view.header_stop());
    assert!(f.view.focus_header());
    assert_eq!(f.view.focus(), Some(list::CONVERSATIONS_BUTTON));
    f.view.set_settings_open(true);
    assert_eq!(f.view.focus(), Some(region::SETTINGS_BUTTON));
    assert!(f.press(region::SETTINGS_BUTTON));
    assert!(!f.view.settings_shown());
    assert_eq!(f.view.focus(), None);
    assert!(f.view.header_stop());
}

/// **No header stop before the tab knows its Bot**: there is no *Settings*
/// to land on, so the rotation skips the tab rather than landing nowhere.
#[test]
fn a_tab_that_does_not_know_its_bot_has_no_header_stop() {
    let mut f = fixture();
    assert!(!f.view.header_stop());
    assert!(!f.view.focus_header());
    assert_eq!(f.view.focus(), None);
}

/// **A Bot's name in any of the eight languages is saved as typed.** Text
/// that arrives with a key — an Arabic or accented layout's letters — is
/// kept byte for byte by the name field, so the owner is sent exactly that
/// name. (Composition through an input method is not delivered to the main
/// window at all; see the Bots design notes §11.)
#[test]
fn a_name_typed_in_any_script_is_saved_as_typed() {
    use winit::keyboard::NamedKey;
    for name in [
        "Investigación",
        "Pesquisa",
        "Recherche",
        "Prüfer",
        "باحث المصادر",
        "资料研究员",
        "資料リサーチャー",
        "Scout مختلط 混合",
    ] {
        let mut f = Fixture::opened(unpaused());
        while f.view.focus() != Some(NAME_FIELD) {
            assert!(key(&mut f.view, named(NamedKey::Tab), None));
        }
        let input = f.view.name_input();
        crate::input_engine::with(|engine| input.borrow_mut().select_all(engine));
        assert!(key(
            &mut f.view,
            WinitKey::Character(name.into()),
            Some(name)
        ));
        assert_eq!(f.view.settings().name_shown(), name);
        assert!(key(&mut f.view, named(NamedKey::Enter), None));
        let (_, sent) = f.wrote();
        let BotCommand::Update { config, .. } = sent else {
            panic!("the name is saved through Update");
        };
        assert_eq!(config.name, name, "byte for byte");
    }
}

#[test]
fn an_avatar_only_save_publishes_the_new_face_to_the_roster() {
    let mut f = Fixture::opened(unpaused());
    assert!(f.view.take_roster_news().is_none());
    assert!(f.view.perform(Act::Avatar(1)));
    assert!(f.press(SAVE_NAME));
    let (request, sent) = f.wrote();
    let BotCommand::Update { config, .. } = sent else {
        panic!("the avatar is saved through Update");
    };
    assert_eq!(config.name, f.bot.config.name);
    assert_eq!(config.avatar, Some(1));
    let mut saved = f.bot.clone();
    saved.config = config;
    saved.revision += 1;
    f.reply(request, Ok(BotResponse::Bot { bot: saved.clone() }));

    assert_eq!(f.view.avatar(), Some(1));
    let news = f
        .view
        .take_roster_news()
        .expect("avatar-only roster update");
    assert_eq!(news, saved);
    assert_eq!(crate::bots::roster::RosterBot::from(news).avatar, 1);
    assert!(f.view.take_roster_news().is_none(), "published once");
}

// ------------------------------------------------ conversations (S8)

fn bot_page(
    bot: &Bot,
    rows: &[(ChatId, koru_ai_core::bots::BotChatPurpose)],
) -> koru_ai_core::bots::BotChatPage {
    koru_ai_core::bots::BotChatPage {
        view: None,
        chats: rows
            .iter()
            .enumerate()
            .map(|(i, (id, purpose))| koru_ai_core::bots::BotConversation {
                activity: None,
                chat: koru_ai_core::Chat {
                    id: *id,
                    title: format!("Conversation {i}"),
                    private: false,
                    current_model: bot.config.model.clone(),
                    branched_from: None,
                    agent_working_folder: None,
                    agent_mode: None,
                    agent_fast: None,
                    pinned_at: None,
                    profile_id: None,
                    bot: None,
                    created_at: koru_ai_core::Timestamp::from_millis(10 - i as i64),
                    updated_at: koru_ai_core::Timestamp::from_millis(10 - i as i64),
                },
                label: koru_ai_core::bots::BotChatLabel {
                    bot_id: bot.id,
                    bot_name: bot.config.name.clone(),
                    purpose: *purpose,
                },
            })
            .collect(),
        next_cursor: None,
    }
}

/// A Bot tab that knows its Bot, shown, its list answered with `rows` —
/// and the main conversation first, as the owner always lists it unless
/// it is in Trash.
fn listed(rows: &[(ChatId, koru_ai_core::bots::BotChatPurpose)]) -> Fixture {
    let mut f = Fixture::opened(unpaused());
    f.view.set_settings_open(false);
    f.view.shown_pass(None);
    let seq = f.listed();
    let mut rows = rows.to_vec();
    if !rows.iter().any(|(chat, _)| *chat == f.bot.main_chat) {
        rows.insert(
            0,
            (f.bot.main_chat, koru_ai_core::bots::BotChatPurpose::Main),
        );
    }
    let page = bot_page(&f.bot, &rows);
    f.answers
        .send(Answer::Chats {
            seq,
            bot: f.bot.id,
            result: Ok(page),
        })
        .unwrap();
    assert!(f.view.poll());
    f
}

#[test]
fn threads_open_only_listed_conversations_and_leave_main_in_place() {
    use super::context_library::{Action, Surface};
    let other = ChatId::new();
    let mut f = listed(&[(other, koru_ai_core::bots::BotChatPurpose::Additional)]);
    let mut panel = Surface::default();
    panel.update(
        f.view.context_activity(1),
        Rect::new(0., 0., 360., 480.),
        false,
    );
    let action = panel.action(super::list::conversation_key(other)).unwrap();
    assert_eq!(action, Action::Thread(other));
    assert!(
        !f.view
            .perform_context_library(Action::Thread(ChatId::new()))
    );
    assert!(
        !f.view
            .perform_context_library(Action::Thread(f.bot.main_chat))
    );
    assert!(f.view.pending_conversation_open.is_none());
    assert!(f.view.perform_context_library(action));
    let target = f.view.pending_conversation_open.unwrap();
    assert_eq!((target.bot, target.chat), (f.bot.id, other));
    assert_eq!(f.view.chat, f.bot.main_chat);
}

/// **A Bot's conversations sit beside the one shown, open only**: read
/// through the tab's own link, the shared list's rows with no pin, ⋯ or
/// Delete; choosing one shows it in the tab, which is found by it from then
/// on; the header marks the main one only while it is the one shown.
#[test]
fn the_tab_lists_its_conversations_and_shows_the_one_chosen() {
    let mut f = Fixture::opened(unpaused());
    let (main, other) = (f.bot.main_chat, ChatId::new());
    f.view.set_settings_open(false);
    f.view.shown_pass(None);
    let seq = f.listed();
    let page = bot_page(
        &f.bot,
        &[
            (main, koru_ai_core::bots::BotChatPurpose::Main),
            (other, koru_ai_core::bots::BotChatPurpose::Additional),
        ],
    );
    f.answers
        .send(Answer::Chats {
            seq,
            bot: f.bot.id,
            result: Ok(page),
        })
        .unwrap();
    assert!(f.view.poll());
    // An active Bot's rows offer one conversation's Trash (S14): the ⋯
    // menu and Delete, never the pin.
    assert_eq!(
        f.view.conversations.surface.row_actions(),
        koru_chats_ui::RowActions {
            pin: false,
            menu: true,
            delete: true
        }
    );
    assert_eq!(f.view.conversations.listed().len(), 2);
    let tree = f.view.with_frame(|_, frame| {
        (
            frame.contains(list::CONVERSATIONS),
            frame.contains(list::NEW_CONVERSATION),
            frame.contains(MAIN_MARK),
        )
    });
    assert_eq!(
        tree,
        (false, false, false),
        "navigation belongs to the Bot roster"
    );

    f.view.conversations.surface.ask_open(other);
    assert!(f.view.shown_pass(None));
    // Decision 1: choosing a non-main conversation asks the window to open it
    // in its own closable tab, leaving the Bot's main tab on its main chat.
    assert_eq!(f.view.chat_id(), main, "main tab stays on main chat");
    assert!(matches!(
        f.view.take_open_request(),
        Some(OpenRequest::Conversation(target)) if target.chat == other && target.bot == f.bot.id
    ));
    // The main conversation is marked in the words its row shows.
    let named = f.view.conversation_name(main);
    let shown = koru_i18n::fill(
        t(Lang::En, Words::BotsMainConversationTitled),
        &["Conversation 0"],
    );
    assert!(named.starts_with(&shown), "{named}");
}

/// **A Bot's conversations are titled as AI chats are, one vocabulary
/// everywhere** (the second window run: a new conversation read as the
/// Bot's name, so two rows read the same; the main one was marked only for
/// a screen reader; the roster called it *Another conversation*; its Trash
/// question read exactly as the Bot's own). Titles as the owner lists
/// them (`list_bot_chats`): the main conversation carries the Bot's name;
/// a new one `koru_ai_core::NEW_CHAT_TITLE`, as the engine now makes it; an
/// older one the Bot's name; one renamed, its own.
#[test]
fn a_bots_conversations_are_titled_as_ai_chats_are() {
    let (new, older, named) = (ChatId::new(), ChatId::new(), ChatId::new());
    let mut f = Fixture::opened(unpaused());
    f.view.set_settings_open(false);
    f.view.shown_pass(None);
    let seq = f.listed();
    let mut page = bot_page(
        &f.bot,
        &[
            (f.bot.main_chat, koru_ai_core::bots::BotChatPurpose::Main),
            (new, koru_ai_core::bots::BotChatPurpose::Additional),
            (older, koru_ai_core::bots::BotChatPurpose::Additional),
            (named, koru_ai_core::bots::BotChatPurpose::Additional),
        ],
    );
    let name = f.bot.config.name.clone();
    page.chats[0].chat.title = name.clone();
    page.chats[1].chat.title = koru_ai_core::NEW_CHAT_TITLE.into();
    page.chats[2].chat.title = name.clone();
    page.chats[3].chat.title = "Builder forums".into();
    f.answers
        .send(Answer::Chats {
            seq,
            bot: f.bot.id,
            result: Ok(page),
        })
        .unwrap();
    f.view.poll();
    f.view.shown_pass(None);
    let lang = f.view.lang;
    // The rows the shared list draws.
    let drawn = |chat: ChatId| {
        f.view
            .conversations
            .surface
            .chats()
            .iter()
            .find(|row| row.id == chat)
            .map(|row| koru_chats_ui::text::title(lang, row).to_owned())
            .expect("listed")
    };
    assert_eq!(
        drawn(f.bot.main_chat),
        t(lang, Words::BotsMainConversation),
        "the main one, marked where a person sees it"
    );
    assert_eq!(
        drawn(new),
        t(lang, Words::ChatsNew),
        "new, in the reader's words"
    );
    assert_eq!(
        drawn(older),
        t(lang, Words::ChatsNew),
        "never the Bot's name twice"
    );
    assert_eq!(drawn(named), "Builder forums");
    // The Trash question names it as a conversation of its Bot.
    let (title, _, _) = f
        .view
        .conversation_trash_words(new, crate::bots::stops::WorkNow::Unknown)
        .expect("asked");
    let (bot_title, _, _) = f
        .view
        .confirm_words(
            crate::bots::lifecycle::Ask::Trash,
            crate::bots::stops::WorkNow::Unknown,
        )
        .expect("asked");
    assert_eq!(
        title,
        koru_i18n::fill(
            t(lang, Words::BotsTrashConversationTitle),
            &[t(lang, Words::ChatsNew), name.as_str()]
        )
    );
    assert_ne!(title, bot_title, "never the Bot's own question");
    // The roster's activity row says the same words.
    let titles: std::collections::HashMap<ChatId, String> =
        f.view.conversation_titles().into_iter().collect();
    assert_eq!(titles[&named], "Builder forums");
    assert_eq!(titles[&new], t(lang, Words::ChatsNew));
}

/// ***New conversation* asks the owner and shows what it made**; the list
/// reads again so it joins the rows.
#[test]
fn new_conversation_shows_what_the_owner_made() {
    let mut f = listed(&[]);
    assert!(f.view.perform(region::Act::NewConversation));
    let (request, command) = f.wrote();
    assert!(matches!(command, BotCommand::CreateChat { bot_id, .. } if bot_id == f.bot.id));
    let made = ChatId::new();
    f.reply(
        request,
        Ok(BotResponse::Chat {
            reference: koru_ai_core::bots::BotChatReference {
                bot_id: f.bot.id,
                chat_id: made,
            },
        }),
    );
    f.view.shown_pass(None);
    assert_eq!(f.view.chat_id(), f.bot.main_chat, "main tab stays on main");
    assert!(matches!(
        f.view.take_open_request(),
        Some(OpenRequest::Conversation(target)) if target.chat == made && target.bot == f.bot.id
    ));
    f.listed();
}

/// ***New conversation* on a Bot archived meanwhile is refused in the
/// person's words** (P1.7's `bot_archived`), the tab stays on its
/// conversation, and the Bot is read again so the header can say it is
/// archived.
#[test]
fn new_conversation_on_an_archived_bot_says_so_and_reads_the_bot() {
    let mut f = listed(&[]);
    let shown = f.view.chat_id();
    assert!(f.view.perform(region::Act::NewConversation));
    let (request, _) = f.wrote();
    f.reply(
        request,
        Err(Failure::Refused(crate::bots::settings::BOT_ARCHIVED.into())),
    );
    assert_eq!(
        f.view.conversations.create_refused(),
        Some(Words::BotsErrArchived)
    );
    f.view.shown_pass(None);
    assert_eq!(f.view.chat_id(), shown, "still on its conversation");
    f.asked();
}

/// **A Branch moves the tab to the branch**, and the list reads again to
/// show it: the owned surface is what the branch rebinds.
#[test]
fn a_branch_moves_the_tab_to_the_branch_and_reads_the_list() {
    let mut f = listed(&[]);
    let branch = ChatId::new();
    let facts = f.view.facts().cloned().expect("known");
    f.view
        .conversation_mut()
        .expect("bound")
        .bind_owned(koru_ai_ui::OwnedConversation {
            chat: branch,
            destination: facts.home,
            provider: facts.provider.clone(),
            offers: BOT_OFFERS,
            refusals: BOT_REFUSALS,
        });
    f.view.shown_pass(None);
    assert_eq!(f.view.chat_id(), branch);
    f.listed();
    // And a later read of the Bot keeps it there.
    assert!(f.view.ask());
    let seq = f.asked();
    let bot = f.bot.clone();
    f.answer(seq, bot.id, Ok(bot));
    assert_eq!(f.view.chat_id(), branch, "not snapped back to the main one");
}

/// **A hidden tab's list sends nothing; shown again it reads once**, and a
/// failed read keeps the rows.
#[test]
fn a_hidden_tabs_list_reads_once_when_shown_again() {
    let other = ChatId::new();
    let mut f = listed(&[(other, koru_ai_core::bots::BotChatPurpose::Additional)]);
    f.view.hidden();
    let mut ws = koru_core::schema::WorkspaceDoc::create(koru_core::WorkspaceId::new(), "t")
        .expect("a document");
    View::maintain(&mut f.view, &mut ws, std::time::Instant::now());
    assert!(
        f.commands
            .try_iter()
            .all(|command| !matches!(command, Command::ListChats { .. })),
        "hidden: no list read"
    );
    f.view.shown_pass(None);
    let seq = f.listed();
    f.answers
        .send(Answer::Chats {
            seq,
            bot: f.bot.id,
            result: Err(Failure::lost()),
        })
        .unwrap();
    f.view.poll();
    assert_eq!(f.view.conversations.listed().len(), 2, "kept");
    assert_eq!(
        f.view.conversations.notice(),
        Some(Words::BotsConversationsUnavailable)
    );
}

// ------------------------------- a change still being delivered (P1.8)

/// Every published control, depth first.
fn every_control(controls: Vec<Control>) -> Vec<Control> {
    let mut out = Vec::new();
    for mut control in controls {
        let children = std::mem::take(&mut control.children);
        out.push(control);
        out.extend(every_control(children));
    }
    out
}

/// The published words of the region's control `key`, if it is published.
fn published(view: &BotView, key: Key) -> Option<String> {
    every_control(view.controls())
        .into_iter()
        .find(|control| control.key == key)
        .map(|control| control.label)
}

/// **A Pause the owner renewed is said as still being delivered — never as
/// not applied — holds the commands the owner would refuse inert, and goes
/// by itself.** The fakes answer as the engine does after a Pause its
/// execution owner refused as conflicting: `read_operation` of the person's
/// own request answers `rejected` (`settle_refused_bot_pause`,
/// `crates/koru-ai-sqlite/src/repository/bots/admission.rs`), and the Bot's
/// `read` says paused with `pending_change` naming the AI owner's renewal
/// (`bot_pending_change`, `apps/koru-ai-server/src/worker/bots/admission.rs`).
/// While the read names it, the Bot is read again on the bounded clock
/// while shown; once it names nothing, the sentence and the inert state go.
#[test]
fn a_renewed_pause_is_said_as_still_being_delivered_and_goes_by_itself() {
    let mut f = Fixture::opened(unpaused());
    assert!(f.press(PAUSE));
    let (pause, _) = f.wrote();
    let bot = f.bot.clone();
    f.reply(
        pause,
        Ok(pending(
            pause,
            &bot,
            BotOperationKind::Pause,
            BotOperationStatus::Pending,
        )),
    );
    f.reply(
        pause,
        Ok(pending(
            pause,
            &bot,
            BotOperationKind::Pause,
            BotOperationStatus::Rejected,
        )),
    );
    assert!(
        f.keys().contains(&PAUSE_PENDING),
        "on its way until the read says"
    );
    assert!(
        !f.keys().contains(&SETTINGS_NOTICE),
        "never *not applied* on its own"
    );
    // The read the rejection left owed.
    f.view.shown_pass(None);
    let seq = f.asked();
    let mut renewed = bot.clone();
    renewed.paused = true;
    renewed.revision += 2;
    renewed.pending_change = Some(koru_ai_core::bots::BotPendingChange {
        request_id: BotRequestId::mint(),
        kind: BotOperationKind::Pause,
        since_ms: 1,
        last_answer: Some("bot_conflict".into()),
    });
    f.answer(seq, bot.id, Ok(renewed.clone()));
    assert!(!f.keys().contains(&SETTINGS_NOTICE), "nothing refused");
    assert_eq!(
        published(&f.view, SETTINGS_DELIVERING).as_deref(),
        Some(t(f.view.lang, Words::BotsDeliveringPause)),
        "which change is still on its way"
    );
    let inert = |f: &Fixture, key| {
        f.view
            .with_frame(|_, frame| frame.node(key).is_some_and(|node| node.disabled))
    };
    assert!(inert(&f, PAUSE), "*Resume bot* inert, not hidden");
    assert!(!f.view.settings().can_toggle_pause());
    f.press(PAUSE);
    assert!(
        !f.commands
            .try_iter()
            .any(|command| matches!(command, Command::Write { .. })),
        "a press sends nothing"
    );
    // Read again on the bounded clock while shown.
    let due = f
        .view
        .bot_read_next
        .expect("read again while it is delivered");
    f.view.bot_read_next = Some(due.min(std::time::Instant::now()));
    f.view.shown_pass(None);
    let seq = f.asked();
    renewed.pending_change = None;
    f.answer(seq, bot.id, Ok(renewed));
    assert_eq!(published(&f.view, SETTINGS_DELIVERING), None, "delivered");
    assert!(!inert(&f, PAUSE), "offered again");
    assert_eq!(f.view.bot_read_next, None, "and no more reads of its own");
}

/// **An Archive refused because a change is still being delivered says
/// which change**, once the Bot's read names it (`bot_operation_pending`,
/// `BotError::Settling`): the specific sentence in the tab's lifecycle
/// block, never only *an earlier change*.
#[test]
fn an_archive_refused_while_a_resume_is_delivered_says_so() {
    let mut bot = unpaused();
    bot.pending_change = Some(koru_ai_core::bots::BotPendingChange {
        request_id: BotRequestId::mint(),
        kind: BotOperationKind::Resume,
        since_ms: 1,
        last_answer: None,
    });
    let mut f = Fixture::opened(bot);
    assert!(f.view.begin_lifecycle(crate::bots::lifecycle::Ask::Archive));
    let (archive, _) = f.wrote();
    f.reply(
        archive,
        Err(Failure::Refused(
            crate::bots::settings::BOT_OPERATION_PENDING.into(),
        )),
    );
    let said = f.view.lifecycle_said().expect("the refusal is said");
    assert_eq!(said.words, Words::BotsDeliveringResume);
    assert!(said.refused);
}

/// **The mode chip as it was drawn** (P1.8 §20): the properties of the
/// shared button painted inside the chip's element, read from the
/// inspector over the tab's own frame — what reached the scene, not what
/// the tab meant to draw.
fn mode_chip_drawn(view: &BotView) -> std::collections::HashMap<String, String> {
    let snapshot = view.with_frame(|tree, frame| {
        let capture = koru_draw::inspect::Frame::begin(
            1,
            vello::kurbo::Affine::IDENTITY,
            vello::kurbo::Rect::new(0.0, 0.0, 4000.0, 4000.0),
        );
        let mut scene = vello::Scene::new();
        crate::input_engine::with(|engine| {
            frame.paint(tree, &mut scene, vello::kurbo::Affine::IDENTITY, engine)
        });
        capture.finish()
    });
    let chip = snapshot
        .records
        .iter()
        .position(|record| record.name == "Bot mode chip")
        .expect("the mode chip is drawn");
    let button = snapshot
        .records
        .iter()
        .find(|record| record.parent == Some(chip) && record.name == "KoruButton")
        .expect("drawn by the shared button");
    button
        .properties
        .iter()
        .map(|property| (property.name.to_owned(), property.value.clone()))
        .collect()
}

/// The ink role a drawn property names: `Ink::Notice` of
/// `Ink::Notice -> #rrggbb`.
fn ink_of(drawn: &std::collections::HashMap<String, String>, name: &str) -> String {
    drawn
        .get(name)
        .unwrap_or_else(|| panic!("no {name} drawn: {drawn:?}"))
        .split(" -> ")
        .next()
        .unwrap_or_default()
        .to_owned()
}

/// The lifecycle half of the tab (S14).
mod agent;
mod create;
mod library;
mod lifecycle;
mod mentions;
mod onboard;

// ------------------------------------------- the first window run, finding 8

/// The published node of the Bot tab whose locator ends in `#part`.
fn node_of(view: &BotView, part: &str) -> Option<koru_workspace_host::accessibility::SemanticNode> {
    fn find(
        node: &koru_workspace_host::accessibility::SemanticNode,
        part: &str,
    ) -> Option<koru_workspace_host::accessibility::SemanticNode> {
        if node.occurrence.part.name() == part {
            return Some(node.clone());
        }
        node.children.iter().find_map(|child| find(child, part))
    }
    find(&crate::bots::tests::bot_tab_tree(view), part)
}

/// **Every control is published with what a client can do to it, and
/// its state as the platform reads it** (the first window run: *Settings*
/// with no Invoke, the access choices with no pattern and no state). A
/// button is pressable and says no selection — a selection takes its
/// Invoke away (`accesskit_consumer::Node::is_invocable`); a radio button
/// says checked, which is what `accesskit_windows` reads for its
/// SelectionItem; a field takes a client's text.
#[test]
fn controls_are_published_with_their_actions_and_states() {
    use accesskit::{Action, Role, Toggled};
    let mut f = Fixture::opened(unpaused());
    let settings = node_of(&f.view, region::SETTINGS_BUTTON.part).expect("Settings");
    assert_eq!(settings.role, Role::Button);
    assert!(settings.actions.contains(&Action::Click), "pressable");
    assert_eq!(settings.selected, None, "no selection on a button");
    assert!(f.press(ACCESS));
    let segments: Vec<_> = region::ACCESS_SEGMENTS
        .iter()
        .map(|key| node_of(&f.view, key.part).expect("a segment"))
        .collect();
    for segment in &segments {
        assert_eq!(segment.role, Role::RadioButton);
        assert!(segment.actions.contains(&Action::Click));
        assert_eq!(segment.selected, None);
    }
    assert_eq!(segments[0].toggled, Some(Toggled::True), "the chosen one");
    assert_eq!(segments[1].toggled, Some(Toggled::False));
    assert!(f.press(GENERAL));
    let name = node_of(&f.view, region::NAME_FIELD.part).expect("the name");
    assert!(name.actions.contains(&Action::SetValue));
    // The two lines drawn and once not published.
    for (part, words) in [
        (region::SELECTED_PAGES_TITLE.part, Words::BotsSelectedPages),
        (region::RUNS_HERE.part, Words::BotsNewBotLocalNote),
    ] {
        assert!(f.press(if part == SELECTED_PAGES_TITLE.part {
            ACCESS
        } else {
            GENERAL
        }));
        let line = node_of(&f.view, part).unwrap_or_else(|| panic!("{part} published"));
        assert_eq!(line.role, Role::Label);
        assert_eq!(line.label.as_deref(), Some(t(Lang::En, words)));
    }
}

/// **A client's text lands in the field as typing it would**: the name
/// field shows it and the draft holds it (it was published writable and
/// ignored a set-value). Nothing for a key that is no field.
#[test]
fn a_clients_text_sets_the_name_as_typing_would() {
    let mut f = Fixture::opened(unpaused());
    assert!(
        f.view
            .accessibility_set_value(region::NAME_FIELD, "Scout Two")
    );
    assert_eq!(f.view.settings().name_shown(), "Scout Two");
    assert_eq!(
        published(&f.view, region::NAME_FIELD).map(|_| ()),
        Some(()),
        "still published"
    );
    assert_eq!(
        every_control(f.view.controls())
            .into_iter()
            .find(|control| control.key == region::NAME_FIELD)
            .and_then(|control| control.value),
        Some("Scout Two".to_owned())
    );
    assert!(!f.view.accessibility_set_value(region::SETTINGS_BUTTON, "x"));
}

/// **A scroll of the settings republishes their bounds**: the tree's
/// fingerprint moves with every rect, so a client is never left holding
/// where a control was before the wheel.
#[test]
fn a_scroll_of_the_settings_moves_the_published_fingerprint() {
    let mut f = Fixture::opened(unpaused());
    f.view.set_viewport(800.0, 420.0);
    let fingerprint = |view: &BotView| {
        let mut rev = koru_workspace_host::accessibility::Revision::new();
        view.revise(&mut rev);
        rev.finish()
    };
    let before = fingerprint(&f.view);
    let name_before = node_of(&f.view, region::NAME_FIELD.part)
        .and_then(|node| node.bounds)
        .expect("placed");
    f.view.scroll_region(120.0);
    assert_ne!(fingerprint(&f.view), before, "republished after the wheel");
    let name_after = node_of(&f.view, region::NAME_FIELD.part)
        .and_then(|node| node.bounds)
        .expect("placed");
    assert!(
        name_after.y < name_before.y,
        "{name_before:?} → {name_after:?}"
    );
}

/// **While the settings cover the conversation, its composer takes no
/// keys** — entered as the window enters them (`View::key`), with nothing
/// of the settings focused, as after a press on the content's background
/// (the second window run: *hello fixture* typed under the settings went
/// to the hidden composer, and the next message was sent doubled). Closed,
/// the conversation answers again.
#[test]
fn keys_never_reach_the_composer_under_the_settings() {
    let mut f = listed(&[]);
    f.view.set_settings_open(true);
    f.view.focus = None;
    for typed in ["h", "i"] {
        assert!(
            !key(&mut f.view, WinitKey::Character(typed.into()), Some(typed)),
            "{typed}: not the hidden conversation's"
        );
    }
    assert!(
        !key(&mut f.view, named(winit::keyboard::NamedKey::Enter), None),
        "Enter sends nothing"
    );
    f.view.set_settings_open(false);
    assert!(
        key(&mut f.view, WinitKey::Character("h".into()), Some("h")),
        "the conversation, shown, takes typing again"
    );
}

/// **A Bot that changed has its Routines read again** (Steven, 2026-11-26:
/// "Why can't I see the routines?"). A Bot's own `create_routine` changes
/// the Bot; its read used to empty the shown list, say it could not be read
/// and ask for nothing. Now the list stays until a new read answers; a Bot
/// that could not be read still lets its Routines go.
#[test]
fn a_changed_bot_rereads_its_routines_instead_of_dropping_them() {
    use koru_ai_core::bots::routines::*;
    let mut f = fixture();
    let page = BotRoutineListPage {
        bot_id: f.bot.id,
        bot_revision: 1,
        effective_model: BotRoutineModelObservation::Configured {
            provider: f.bot.config.model.provider.clone(),
            requested_model: f.bot.config.model.requested_model.clone(),
        },
        items: vec![],
        next_schedule: None,
    };
    f.view.routines.show(Some(f.bot.id), true);
    f.view.routines.held = Some(std::rc::Rc::new(page.clone()));
    let mut changed = f.bot.clone();
    changed.revision += 1;
    f.view.take(Ok(changed));
    assert!(f.view.routines.held.is_some(), "what was shown stays");
    assert_eq!(f.view.routines.notice, None, "no failure is claimed");
    assert!(
        matches!(f.view.routines.read(), Some(Command::ReadRoutines { .. })),
        "the list is read again"
    );

    f.view.routines.held = Some(std::rc::Rc::new(page));
    f.view.take(Err(Failure::Unanswered));
    assert!(f.view.routines.held.is_none(), "an unread Bot lets them go");
}

/// **The settings are as wide as the conversation** (Steven, 2026-12-03:
/// "a max width so it uses more or less the same width as the chat
/// surface"): in a wide tab the cards stop at the chat column's measure,
/// centred; in a narrow one they take the whole width.
#[test]
fn the_settings_keep_the_chat_columns_measure() {
    let mut f = Fixture::opened(unpaused());
    f.view.set_viewport(2000.0, 1600.0);
    let (region, content) = f.view.with_frame(|_, frame| {
        (
            frame.node(SETTINGS).expect("the region").rect,
            frame
                .rect_of("Bot settings content")
                .expect("the settings column"),
        )
    });
    assert!(
        (content.w - koru_ai_ui::CONTENT_MAX_W).abs() < 0.5,
        "the chat column's measure: {content:?}"
    );
    let left = content.x - region.x;
    let right = region.x + region.w - (content.x + content.w);
    assert!((left - right).abs() < 16.0, "centred: {left} and {right}");

    f.view.set_viewport(500.0, 1600.0);
    let (region, content) = f.view.with_frame(|_, frame| {
        (
            frame.node(SETTINGS).expect("the region").rect,
            frame.rect_of("Bot settings content").expect("the column"),
        )
    });
    assert!(
        content.w > region.w - 24.0,
        "a narrow tab gives the settings its width: {content:?} in {region:?}"
    );
}

#[test]
fn conversation_tab_labels_are_short_and_tooltips_carry_full_details() {
    let between_bots = koru_ai_ui::ManagedTabTitle {
        is_main: false,
        bot_name: "CTO".into(),
        participants: vec!["CTO".into(), "Mina (Bookkeeper)".into()],
        joined: false,
        thread_title: String::new(),
        origin_title: Some("I need around 10 bots, create them".into()),
    };
    assert_eq!(
        short_conversation_tab_label(&between_bots, Lang::En, "CTO"),
        "CTO, Mina"
    );
    assert_eq!(
        full_conversation_tab_tooltip(&between_bots, Lang::En, "CTO"),
        "CTO, Mina (Bookkeeper)\nStarted from: I need around 10 bots, create them"
    );

    let joined = koru_ai_ui::ManagedTabTitle {
        joined: true,
        ..between_bots
    };
    assert_eq!(
        short_conversation_tab_label(&joined, Lang::En, "CTO"),
        "CTO, Mina, you"
    );
    assert!(
        full_conversation_tab_tooltip(&joined, Lang::En, "CTO")
            .starts_with("CTO, Mina (Bookkeeper), you\n")
    );

    let private_untitled = koru_ai_ui::ManagedTabTitle {
        is_main: false,
        bot_name: "Mina (Bookkeeper)".into(),
        participants: vec!["Mina (Bookkeeper)".into()],
        joined: true,
        thread_title: koru_ai_core::NEW_CHAT_TITLE.into(),
        origin_title: None,
    };
    assert_eq!(
        short_conversation_tab_label(&private_untitled, Lang::En, "Mina (Bookkeeper)"),
        "Mina, you"
    );
    assert_eq!(
        full_conversation_tab_tooltip(&private_untitled, Lang::En, "Mina (Bookkeeper)"),
        "Mina (Bookkeeper), you"
    );

    let private_titled = koru_ai_ui::ManagedTabTitle {
        thread_title: "November budget review".into(),
        ..private_untitled
    };
    assert_eq!(
        short_conversation_tab_label(&private_titled, Lang::En, "Mina (Bookkeeper)"),
        "November budget review"
    );
    assert_eq!(
        full_conversation_tab_tooltip(&private_titled, Lang::En, "Mina (Bookkeeper)"),
        "Mina (Bookkeeper) · November budget review"
    );
}

#[test]
fn ambient_face_ticks_reuse_cached_bot_chrome_layout_and_resize_invalidates() {
    let mut f = Fixture::opened(unpaused());
    f.view.settings_open = false;
    View::set_viewport(&mut f.view, 900.0, 600.0);
    f.view.with_frame(|_, _| {});
    let after_first = f.view.work().layouts;
    assert!(after_first >= 1);

    // Ambient face pose changes do not rebuild the outer/header/column layout.
    f.view.set_face_pose(koru_draw::face::FacePose::at(800, 0));
    f.view.with_frame(|_, _| {});
    assert_eq!(
        f.view.work().layouts,
        after_first,
        "face pose tick reuses cached chrome layout"
    );

    // Resizing invalidates the cache.
    View::set_viewport(&mut f.view, 960.0, 600.0);
    f.view.with_frame(|_, _| {});
    assert_eq!(
        f.view.work().layouts,
        after_first + 1,
        "resize invalidates cached chrome layout"
    );
}

#[test]
fn only_live_scope_offers_can_change_access_and_late_replies_never_revert_another_window() {
    use crate::bots_hub::{Features, Scope, Snapshot, Update};
    use koru_ai_core::bots::{BotActivityPage, BotScope, BotSummary};
    let mut bot = unpaused();
    bot.summary = Some(BotSummary::default());
    let scope = Scope {
        profile: uuid::Uuid::new_v4(),
        owner: 1,
        workspace: bot.home_workspace,
    };
    let update = |bot: &Bot, enabled: bool| {
        let features = Features {
            scope: enabled,
            ..Default::default()
        };
        Update {
            features,
            instruction_pages: None,
            problem: None,
            revision: None,
            wake: None,
            snapshot: Some(std::sync::Arc::new(Snapshot {
                bots: vec![bot.clone()],
                features,
                progress: None,
                waiting: None,
                rooms: vec![],
                archived_rooms: vec![],
                room_replies: vec![],
                creations: crate::bots::link::Listing::all(vec![]),
                activity: BotActivityPage {
                    entries: vec![],
                    rooms: vec![],
                    truncated: false,
                    next_cursor: None,
                },
            })),
        }
    };
    let mut first = Fixture::opened(bot.clone());
    let mut second = Fixture::opened(bot.clone());
    for f in [&mut first, &mut second] {
        assert!(f.press(ACCESS));
        f.view.scope_update(scope, update(&bot, false));
        assert!(f.view.scope_key().is_none());
        assert!(f.view.scope_update(scope, update(&bot, true)));
        f.publishable("available in profile");
    }
    let initial = first.view.scope_key().unwrap();
    assert!(first.keys().contains(&initial));
    assert!(first.press(initial));
    assert!(!first.view.perform(region::Act::SetScope(initial)));
    let (request, command) = first.wrote();
    assert!(
        matches!(command,BotCommand::SetScope{bot_id,profile,workspace,expected_revision,scope:BotScope::Profile,..}
        if bot_id==bot.id&&profile.as_uuid()==scope.profile&&workspace==scope.workspace&&expected_revision==bot.revision)
    );
    bot.summary.as_mut().unwrap().scope = BotScope::Profile;
    bot.revision += 1;
    for f in [&mut first, &mut second] {
        assert!(f.view.scope_update(scope, update(&bot, true)));
        assert!(f.view.settings.global());
        assert!(!f.view.perform(region::Act::SetScope(initial)));
    }
    let next = second.view.scope_key().unwrap();
    assert!(second.press(next));
    let (reset, command) = second.wrote();
    assert!(matches!(
        command,
        BotCommand::SetScope {
            scope: BotScope::Workspace,
            ..
        }
    ));
    let mut local = bot.clone();
    local.summary.as_mut().unwrap().scope = BotScope::Workspace;
    local.revision += 1;
    second.reply(reset, Ok(BotResponse::Bot { bot: local.clone() }));
    first.view.scope_update(scope, update(&local, true));
    first.reply(request, Ok(BotResponse::Bot { bot }));
    assert!(!first.view.settings.global());
    assert!(!second.view.settings.global());
    let last = first.view.scope_key().unwrap();
    first.view.scope_update(scope, update(&local, false));
    assert!(!first.keys().contains(&last));
    assert!(!first.view.perform(region::Act::SetScope(last)));
}
