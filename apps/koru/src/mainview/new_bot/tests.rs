// SPDX-License-Identifier: MPL-2.0

//! The first-bot surfaces in the window: when the empty view is shown, what
//! the dialog owns while it stands, where the keyboard goes back, what a
//! finished creation opens, and the one clock the faces share.

use std::time::{Duration, Instant};

use accesskit::Role;
use koru_ai_core::bots::{
    BotActivity, BotActivityState, BotCommand, BotCreation, BotCreationPhase, BotCreationStage,
    BotId, BotResponse,
};
use koru_draw::face::FacePose;
use koru_store_core::ids::WorkspaceId;
use koru_workspace_host::View;
use koru_workspace_host::accessibility::{Scope, SemanticNode, ViewSlot, WindowSlot};
use koru_workspace_host::routing::{Blockers, ModalKind};
use winit::keyboard::{Key, NamedKey};

use super::*;
use crate::bots::BotView;
use crate::bots::link::{Answer, BotsLink, Command};
use crate::bots::roster::RosterBot;
use crate::bots::view::new_bot::NewBotDialog;
use crate::mainview::harness::*;
use crate::mainview::{MenuAction, MenuSubject};

const WINDOW: WindowSlot = WindowSlot::from_raw(1);
const VIEW: ViewSlot = ViewSlot::from_raw(1);

/// The window's workspace, as the Bot service names it.
fn home(v: &MainView) -> WorkspaceId {
    WorkspaceId::from_uuid(v.current_workspace().expect("a workspace").as_uuid())
}

/// A window on a document, its sidebar open on the Bots panel, whose
/// roster has not answered yet.
fn on_bots() -> (MainView, koru_workspace::Workspace) {
    let (mut v, w) = on_document();
    v.seat_accessibility(WINDOW);
    if !v.sidebar.is_open() {
        assert!(v.toggle_sidebar(), "the column would not open");
    }
    v.explore.show_bots();
    let home = home(&v);
    v.explore.bots_mut().set_workspace(Some(home));
    (v, w)
}

fn listed(v: &mut MainView, bots: Vec<RosterBot>) {
    v.explore.bots_mut().listed_for_test(bots);
}

fn a_bot(v: &MainView, name: &str) -> koru_ai_core::bots::Bot {
    crate::bots::tests::bot(BotId::mint(), home(v), name, false)
}

fn named(key: NamedKey) -> Key {
    Key::Named(key)
}

fn press(
    v: &mut MainView,
    w: &mut koru_workspace::Workspace,
    key: Key,
    text: Option<&str>,
) -> bool {
    View::key(v, &mut w.ws, &key, text, NONE)
}

fn all_nodes(v: &MainView) -> Vec<SemanticNode> {
    fn flatten(node: &SemanticNode, out: &mut Vec<SemanticNode>) {
        out.push(node.clone());
        for child in &node.children {
            flatten(child, out);
        }
    }
    let roots = v.semantics(VIEW, Scope::Whole);
    crate::bots::tests::assert_publishable("the window", &roots);
    let mut out = Vec::new();
    for node in &roots {
        flatten(node, &mut out);
    }
    out
}

fn locators(v: &MainView) -> Vec<String> {
    all_nodes(v)
        .iter()
        .map(|node| node.occurrence.locator())
        .collect()
}

/// **The embedded *New bot* surface is shown when the workspace has no Bot,
/// and only then.** Not before the roster has answered (a roster still loading
/// is never *no Bots*), not with one Bot, not while another navigator view is
/// showing, not with the sidebar shut, and not over a Bot tab.
#[test]
fn the_empty_view_appears_with_no_bots_and_not_with_one() {
    let (mut v, _w) = on_bots();
    assert!(
        !v.bots_empty_visible(),
        "the roster has not answered: not known to be empty"
    );
    listed(&mut v, Vec::new());
    assert!(v.bots_empty_visible(), "answered with none");
    let nodes = all_nodes(&v);
    let published: Vec<String> = nodes.iter().map(|node| node.occurrence.locator()).collect();
    assert!(
        published.iter().any(|l| l.contains("s:new-bot#name")),
        "its name field is published: {published:?}"
    );
    assert!(published.iter().any(|l| l.contains("s:new-bot#create")));
    assert!(
        !published.iter().any(|l| l.contains("s:new-bot#close")),
        "embedded surface omits Close"
    );
    assert!(
        !published.iter().any(|l| l.contains("s:new-bot#cancel")),
        "embedded surface omits Cancel"
    );
    assert!(
        !nodes.iter().any(|node| node.role == Role::Dialog),
        "embedded surface is not a modal dialog"
    );
    let focus = v.accessibility_focus(VIEW).expect("a focus").locator();
    assert!(focus.contains("s:new-bot#name"), "{focus}");

    let scout = RosterBot::from(a_bot(&v, "Scout"));
    listed(&mut v, vec![scout.clone()]);
    assert!(!v.bots_empty_visible(), "one Bot: the tabs are back");
    assert!(
        !locators(&v).iter().any(|l| l.contains("s:new-bot")),
        "and nothing of the embedded surface is published"
    );

    listed(&mut v, Vec::new());
    assert!(v.bots_empty_visible());
    v.explore.show_chats();
    assert!(!v.bots_empty_visible(), "another navigator view");
    v.explore.show_bots();
    assert!(v.bots_empty_visible());
    assert!(v.toggle_sidebar());
    assert!(!v.bots_empty_visible(), "the panel is shut");
    assert!(v.toggle_sidebar());
    assert!(v.bots_empty_visible());
    // A Bot tab in front — e.g. a conversation opened from a link — is never covered.
    assert!(v.open_bot_tab(scout));
    assert!(!v.bots_empty_visible(), "the Bot tab shows");
}

/// **The tab the embedded surface covers gets no key and no press.** Typing
/// lands in the embedded surface's name field, Escape does not leak to the
/// tab underneath, and once a Bot exists the document takes keys again.
#[test]
fn the_covered_tab_takes_no_key_while_the_view_is_shown() {
    let (mut v, mut w) = on_bots();
    listed(&mut v, Vec::new());
    assert!(v.bots_empty_visible());
    assert!(
        press(&mut v, &mut w, ch("x"), Some("x")),
        "typing goes to the embedded name field"
    );
    assert_eq!(
        v.first_bot
            .embedded
            .borrow()
            .as_ref()
            .expect("embedded surface")
            .0
            .name(),
        "x"
    );
    assert_eq!(
        v.bots_empty_key(&named(NamedKey::Escape), None, NONE),
        Some(false),
        "Escape is ignored without leaking to the covered tab"
    );
    // A press in the content area is the embedded surface's.
    let c = v.content();
    assert!(v.bots_empty_mouse_down(c.x + 5.0, c.y + 5.0));
    assert!(!v.new_bot_open(), "no modal stacked over embedded view");
    // And a right press there opens no menu of the tab nobody can see.
    assert!(View::context_menu(&mut v, &mut w.ws, c.x + 5.0, c.y + 5.0));
    assert!(v.menu.is_none());
    assert!(v.bots_empty_covers(c.x + 5.0, c.y + 5.0));
    assert!(
        !v.bots_empty_covers(1.0, c.y + 5.0),
        "the panel is not covered"
    );

    let scout = RosterBot::from(a_bot(&v, "Scout"));
    listed(&mut v, vec![scout]);
    assert_eq!(
        v.bots_empty_key(&ch("x"), Some("x"), NONE),
        None,
        "the embedded surface is gone"
    );
    assert!(!v.bots_empty_mouse_down(c.x + 5.0, c.y + 5.0));
    assert!(
        press(&mut v, &mut w, ch("x"), Some("x")),
        "the document's again"
    );
}

#[test]
fn chats_header_plus_offers_both_creators_from_the_visible_button() {
    use crate::bots::roster::inbox;
    let (mut v, w) = on_bots();
    let workspace = home(&v);
    v.refresh_explore(&w.ws, true);
    v.explore.bots_mut().offer_room_for_test(workspace);
    let area = v.explore_area();
    let (x, y) = v.explore.chat_header_anchor(area, inbox::ADD);
    v.explore
        .mouse_down(area, v.viewport, x + 15., y - 15., false);
    assert!(v.maintain_bot_roster_actions());
    let menu = v.menu.take().expect("Chats creation menu");
    let bot = MenuAction::ChatList(Words::BotsNewBot);
    let room = MenuAction::ChatList(Words::RoomNew);
    assert_eq!(menu.items(), &[bot, room]);
    assert!(v.item_is_enabled(&menu, bot) && v.item_is_enabled(&menu, room));
    assert!(v.run_menu_action(menu.subject, bot));
    assert!(v.new_bot_open());
}

#[test]
fn room_form_owns_keys_and_returns_to_plus_without_opening_a_tab() {
    use crate::bots::roster::inbox::NEW_ROOM;
    let (mut v, mut w) = on_bots();
    let workspace = home(&v);
    v.explore.bots_mut().offer_room_for_test(workspace);
    let tabs = v.tabs().len();
    assert!(v.choose_bot_roster_action(None, MenuAction::ChatList(Words::RoomNew)));
    assert_eq!(v.blockers(), Blockers::Modal(ModalKind::NewBot));
    assert!(press(&mut v, &mut w, ch("Q"), Some("Q")));
    v.draw_new_bot(&mut Scene::new(), Affine::IDENTITY);
    let nodes = all_nodes(&v);
    let focus = v.accessibility_focus(VIEW).unwrap();
    let field = nodes.iter().find(|n| n.occurrence == focus).unwrap();
    assert_eq!(field.role, Role::TextInput);
    assert_eq!(field.value.as_deref(), Some("Q"));
    let prior = field.occurrence;
    assert!(press(&mut v, &mut w, named(NamedKey::Escape), None));
    assert!(!v.new_bot_open());
    assert_eq!(
        v.explore.bots().focus(),
        Some(crate::bots::roster::inbox::ADD)
    );
    assert_eq!(v.tabs().len(), tabs);
    assert!(v.explore.bots_mut().press_key(NEW_ROOM));
    v.draw_new_bot(&mut Scene::new(), Affine::IDENTITY);
    assert!(!v.new_bot_is_target(prior));
}

#[test]
fn the_dialog_owns_the_keys_and_escape_returns_the_keyboard() {
    let (mut v, mut w) = on_bots();
    let existing = RosterBot::from(a_bot(&v, "Existing"));
    listed(&mut v, vec![existing]);
    let tabs = v.tabs().len();
    assert!(v.open_new_bot_dialog());
    assert!(v.new_bot_open());
    assert_eq!(v.blockers(), Blockers::Modal(ModalKind::NewBot));
    assert_eq!(v.tabs().len(), tabs, "a dialog, not a tab");

    // The dialog alone is published, as a modal dialog, and its name field has
    // the keyboard.
    let nodes = all_nodes(&v);
    let dialog = nodes
        .iter()
        .find(|node| node.role == Role::Dialog)
        .expect("a dialog");
    assert!(dialog.modal);
    assert_eq!(
        dialog.label.as_deref(),
        Some(koru_i18n::t(
            koru_workspace_host::accessibility::ui_lang(),
            Words::BotsNewBot
        ))
    );
    let focus = v.accessibility_focus(VIEW).expect("a focus").locator();
    assert!(focus.contains("s:new-bot#name"), "{focus}");
    assert!(
        nodes.iter().any(|node| node.occurrence.locator() == focus),
        "the focused control is in the tree"
    );

    // Typing goes to the dialog's name, never to the document under it.
    for letter in ["S", "c"] {
        assert!(press(&mut v, &mut w, ch(letter), Some(letter)));
    }
    assert_eq!(v.first_bot.dialog.as_ref().unwrap().name(), "Sc");
    let field = all_nodes(&v)
        .into_iter()
        .find(|node| node.role == Role::TextInput)
        .expect("the name field");
    assert_eq!(field.value.as_deref(), Some("Sc"));
    // A chord is the dialog's too: nothing under the scrim acts.
    assert!(press(&mut v, &mut w, named(NamedKey::F6), None));
    assert!(v.new_bot_open());

    assert!(press(&mut v, &mut w, named(NamedKey::Escape), None));
    assert!(!v.new_bot_open(), "Escape closes it");
    assert_eq!(v.tabs().len(), tabs, "and nothing was made");
}

/// **The heading's `+` opens the modal when Bots exist, and focuses the
/// embedded surface when there are no Bots**, never stacking a duplicate
/// modal over the embedded surface or opening the old create tab.
#[test]
fn the_heading_opens_the_dialog() {
    let (mut v, w) = on_bots();
    // With no Bots, the embedded surface is already visible: `+` focuses its
    // name field instead of stacking a modal over it.
    listed(&mut v, Vec::new());
    assert!(v.bots_empty_visible());
    assert!(v.apply(&w.ws, crate::panes::Outcome::CreateBot));
    assert!(
        !v.new_bot_open(),
        "no duplicate modal over the embedded surface"
    );
    assert_eq!(
        v.first_bot
            .embedded
            .borrow()
            .as_ref()
            .expect("embedded surface")
            .0
            .focus(),
        crate::bots::view::new_bot::NAME
    );

    let scout = RosterBot::from(a_bot(&v, "Scout"));
    listed(&mut v, vec![scout]);
    let tabs = v.tabs().len();
    assert!(v.apply(&w.ws, crate::panes::Outcome::CreateBot));
    assert!(v.new_bot_open());
    assert!(v.apply(&w.ws, crate::panes::Outcome::CreateBot), "again");
    assert_eq!(v.tabs().len(), tabs, "one dialog, and no tab");
    // The roster's own ask opens it too.
    v.first_bot.dialog = None;
    assert!(v.explore.bots_mut().ask_create());
    v.maintain_bots();
    assert!(v.new_bot_open());
    assert_eq!(v.tabs().len(), tabs);

    // Cancel: the pointer on the dialog's Cancel.
    let cancel = v
        .first_bot
        .dialog
        .as_ref()
        .unwrap()
        .with_frame(|frame, _| frame.node(crate::bots::view::new_bot::CANCEL).unwrap().rect);
    assert!(v.new_bot_mouse_down(cancel.x + cancel.w * 0.5, cancel.y + cancel.h * 0.5));
    assert!(!v.new_bot_open());
    assert_eq!(v.tabs().len(), tabs, "nothing made");

    // A press outside the panel dismisses nothing.
    assert!(v.open_new_bot_dialog());
    assert!(v.new_bot_mouse_down(2.0, 2.0));
    assert!(
        v.new_bot_open(),
        "a name somebody typed is not lost to a stray click"
    );
}

#[cfg(all(windows, feature = "cloud-bot-preview"))]
#[test]
fn cloud_choice_preserves_the_offline_draft_and_requires_sign_in() {
    use koru_agent_wire::AccountStage;
    let (mut v, _) = on_bots();
    v.account_state.stage = AccountStage::SignedOut;
    assert!(v.open_new_bot_dialog());
    v.first_bot
        .dialog
        .as_mut()
        .unwrap()
        .accessibility_set_name("Scout");
    assert!(v.settle_new_bot(Outcome::ChooseCloud));
    assert!(v.first_bot.dialog.is_none());
    assert!(v.settle_confirm(false));
    let draft = v.first_bot.dialog.as_ref().unwrap();
    assert_eq!(draft.name(), "Scout");
    assert!(!draft.cloud);
    assert!(v.settle_new_bot(Outcome::ChooseCloud));
    assert!(v.start_cloud_account_method(koru_ui::button::SignInMethod::Google));
    let mut signed_in = v.account_state.clone();
    signed_in.stage = AccountStage::SignedIn;
    signed_in.active_account_id = Some("test".into());
    koru_workspace_host::View::set_account_state(&mut v, signed_in);
    assert!(v.confirm.is_none());
    assert_eq!(v.first_bot.dialog.as_ref().unwrap().name(), "Scout");
    assert!(v.first_bot.dialog.as_ref().unwrap().cloud);
    assert!(v.first_bot.dialog.as_ref().unwrap().checkout);
}

/// **Manage opens Settings, and only Settings** (Steven, 2026-12-03:
/// "When I click manage, it opens settings and also opens the old new bot
/// page"): the dialog steps aside with its draft, no create tab is put in
/// the strip, and *New bot* brings the same draft back.
#[test]
fn new_bot_runtime_setup_opens_agent_providers_and_keeps_the_draft_aside() {
    let (mut v, _) = on_bots();
    let tabs = v.tabs().len();
    assert!(v.open_new_bot_dialog());
    let dialog = v.first_bot.dialog.as_mut().unwrap();
    dialog.accessibility_set_name("Grok bot");
    let draft = dialog.draft_bot();
    let outcome = dialog.activate(crate::bots::view::new_bot::MANAGE_AGENTS);
    assert_eq!(outcome, Outcome::ManageAgents);
    assert!(v.settle_new_bot(outcome));
    assert!(!v.new_bot_open());
    assert_eq!(v.tabs().len(), tabs + 1, "Settings, and no create tab");
    assert!(
        matches!(&v.tabs().active_tab().view, TabView::Settings(settings)
        if settings.page() == koru_settings_ui::PageId::AgentProviders)
    );
    assert!(
        !v.tabs()
            .iter()
            .any(|tab| matches!(&tab.view, TabView::Bot(_)))
    );

    assert!(v.open_new_bot_dialog());
    let dialog = v.first_bot.dialog.as_ref().unwrap();
    assert_eq!(dialog.name(), "Grok bot", "the draft comes back");
    assert_eq!(dialog.draft_bot(), draft);
    assert!(v.first_bot.parked.is_none());
}

/// **Manage agent providers from the embedded surface** opens Settings without
/// losing the embedded draft; closing Settings reveals the same draft again.
#[test]
fn embedded_manage_agents_opens_settings_and_preserves_draft() {
    let (mut v, mut w) = on_bots();
    listed(&mut v, Vec::new());
    let tabs = v.tabs().len();
    for letter in ["G", "r", "o", "k"] {
        assert!(press(&mut v, &mut w, ch(letter), Some(letter)));
    }
    let (draft, outcome) = {
        let mut slot = v.first_bot.embedded.borrow_mut();
        let (dialog, _) = slot.as_mut().expect("embedded surface");
        (
            dialog.draft_bot(),
            dialog.activate(crate::bots::view::new_bot::MANAGE_AGENTS),
        )
    };
    assert_eq!(outcome, Outcome::ManageAgents);
    assert!(v.settle_bots_empty(outcome));
    assert!(!v.bots_empty_visible(), "Settings is in front");
    assert_eq!(v.tabs().len(), tabs + 1, "Settings, and no create tab");
    assert!(
        matches!(&v.tabs().active_tab().view, TabView::Settings(settings)
        if settings.page() == koru_settings_ui::PageId::AgentProviders)
    );

    // Closing Settings returns to the embedded surface with the draft intact.
    assert!(v.close(v.tabs().active()));
    assert!(v.bots_empty_visible());
    let slot = v.first_bot.embedded.borrow();
    let (dialog, _) = slot.as_ref().expect("embedded draft preserved");
    assert_eq!(dialog.name(), "Grok");
    assert_eq!(dialog.draft_bot(), draft);
}

/// **On success the dialog closes and the new Bot's chat opens**: the
/// owner's answer that the Bot is made turns the dialog's host into that
/// Bot's tab, which the window puts in front. The Create went out once,
/// through the create form's command.
#[test]
fn a_finished_creation_closes_the_dialog_and_opens_the_bots_chat() {
    let (mut v, mut w) = on_bots();
    listed(&mut v, Vec::new());
    let home = home(&v);
    let (link, commands, answers) = BotsLink::test_pair();
    let mut host = BotView::creating_with_link(home, link);
    // An agent for the draft: the catalog is the dialog's own tests'.
    host.create_form_mut()
        .unwrap()
        .edit_model(crate::bots::settings::ModelDraft {
            model: koru_ai_core::ModelSelection {
                provider: koru_ai_core::AiProviderId::parse("agent-codex").unwrap(),
                requested_model: "default".into(),
                default_reasoning: koru_ai_core::ReasoningChoice::Default,
            },
            mode: None,
            fast: None,
        });
    v.first_bot.dialog = Some(Box::new(NewBotDialog::over(host, None, v.viewport)));
    let tabs = v.tabs().len();
    for letter in ["S", "c", "o", "u", "t"] {
        assert!(press(&mut v, &mut w, ch(letter), Some(letter)));
    }
    assert!(
        press(&mut v, &mut w, named(NamedKey::Enter), None),
        "Enter creates"
    );
    let (bot, request, command) = match commands.try_recv().expect("a command went") {
        Command::Write {
            bot,
            request,
            command,
        } => (bot, request, *command),
        _ => panic!("a creation command"),
    };
    let BotCommand::CreateBotWithRole { config, .. } = &command else {
        panic!("the create form's command: {command:?}");
    };
    assert_eq!(config.name, "Scout");
    assert_eq!(config.avatar, Some(0), "the face shown is the face sent");
    assert!(commands.try_recv().is_err(), "once");
    assert!(v.new_bot_open(), "up until the owner answers");
    assert!(v.new_bot_deadline().is_some(), "and waiting for it");

    // The Bot as the owner made it: with the face the request named.
    let mut made = crate::bots::tests::bot(bot, home, "Scout", false);
    made.config.avatar = config.avatar;
    let main_chat = made.main_chat;
    answers
        .send(Answer::Wrote {
            bot,
            request,
            result: Ok(BotResponse::Creation {
                creation: BotCreation {
                    request_id: request,
                    bot_id: bot,
                    home_workspace: home,
                    name: "Scout".into(),
                    stage: BotCreationStage::Completed,
                    phase: BotCreationPhase::RolePending,
                    reason: None,
                    retryable: false,
                    role_page: None,
                    role_page_unconfirmed: false,
                    folder_binding: None,
                    left_behind: None,
                    bot: Some(made),
                },
            }),
        })
        .expect("the dialog's end is open");
    assert!(v.maintain_new_bot());
    assert!(!v.new_bot_open(), "the dialog closed");
    assert_eq!(v.new_bot_deadline(), None);
    assert_eq!(v.tabs().len(), tabs + 1);
    let tab = v.tabs().active_tab();
    assert_eq!(tab.view.chat_id(), Some(main_chat), "its chat is in front");
    assert_eq!(tab.label, "Scout");
    let TabView::Bot(view) = &tab.view else {
        panic!("a Bot tab");
    };
    assert_eq!(view.bot(), Some(bot));
    assert_eq!(view.avatar(), Some(0), "wearing the face it was made with");
    assert!(!v.bots_empty_visible(), "a Bot tab is in front");
}

/// **Dismissing the New bot modal while creation is held parks the modal
/// instead of opening a create tab**: maintenance keeps polling the parked
/// draft, and completion opens the new Bot's chat tab.
#[test]
fn dismissing_a_held_creation_parks_the_modal_and_never_opens_a_create_tab() {
    let (mut v, mut w) = on_bots();
    let existing = RosterBot::from(a_bot(&v, "Existing"));
    listed(&mut v, vec![existing]);
    let home = home(&v);
    let (link, commands, answers) = BotsLink::test_pair();
    let mut host = BotView::creating_with_link(home, link);
    host.create_form_mut()
        .unwrap()
        .edit_model(crate::bots::settings::ModelDraft {
            model: koru_ai_core::ModelSelection {
                provider: koru_ai_core::AiProviderId::parse("agent-codex").unwrap(),
                requested_model: "default".into(),
                default_reasoning: koru_ai_core::ReasoningChoice::Default,
            },
            mode: None,
            fast: None,
        });
    v.first_bot.dialog = Some(Box::new(NewBotDialog::over(host, None, v.viewport)));
    let tabs = v.tabs().len();
    for letter in ["S", "c", "o", "u", "t"] {
        assert!(press(&mut v, &mut w, ch(letter), Some(letter)));
    }
    assert!(press(&mut v, &mut w, named(NamedKey::Enter), None));
    let (bot, request) = match commands.try_recv().expect("a command went") {
        Command::Write { bot, request, .. } => (bot, request),
        _ => panic!("a creation command"),
    };
    // Escape while held closes the modal and parks it — no create tab in the strip.
    assert!(press(&mut v, &mut w, named(NamedKey::Escape), None));
    assert!(!v.new_bot_open());
    assert_eq!(v.tabs().len(), tabs, "no create tab was pushed");
    assert!(v.first_bot.parked.is_some());
    assert!(
        v.new_bot_deadline().is_some(),
        "parked creation still polls"
    );

    let made = crate::bots::tests::bot(bot, home, "Scout", false);
    let main_chat = made.main_chat;
    answers
        .send(Answer::Wrote {
            bot,
            request,
            result: Ok(BotResponse::Creation {
                creation: BotCreation {
                    request_id: request,
                    bot_id: bot,
                    home_workspace: home,
                    name: "Scout".into(),
                    stage: BotCreationStage::Completed,
                    phase: BotCreationPhase::RolePending,
                    reason: None,
                    retryable: false,
                    role_page: None,
                    role_page_unconfirmed: false,
                    folder_binding: None,
                    left_behind: None,
                    bot: Some(made),
                },
            }),
        })
        .unwrap();
    assert!(v.maintain_new_bot());
    assert!(v.first_bot.parked.is_none());
    assert_eq!(v.tabs().len(), tabs + 1);
    assert_eq!(v.tabs().active_tab().view.chat_id(), Some(main_chat));
}

/// **On success from the embedded surface, the new Bot's chat opens**: typing
/// and pressing Enter sends CreateBotWithRole through the embedded host, and
/// once the owner answers Completed the embedded draft becomes the new Bot's
/// tab in front.
#[test]
fn a_finished_embedded_creation_opens_the_bots_chat() {
    let (mut v, mut w) = on_bots();
    listed(&mut v, Vec::new());
    let home = home(&v);
    let (link, commands, answers) = BotsLink::test_pair();
    let mut host = BotView::creating_with_link(home, link);
    host.create_form_mut()
        .unwrap()
        .edit_model(crate::bots::settings::ModelDraft {
            model: koru_ai_core::ModelSelection {
                provider: koru_ai_core::AiProviderId::parse("agent-codex").unwrap(),
                requested_model: "default".into(),
                default_reasoning: koru_ai_core::ReasoningChoice::Default,
            },
            mode: None,
            fast: None,
        });
    *v.first_bot.embedded.borrow_mut() = Some((
        Box::new(NewBotDialog::over_embedded(host, None, v.content())),
        home,
    ));
    let tabs = v.tabs().len();
    for letter in ["S", "c", "o", "u", "t"] {
        assert!(press(&mut v, &mut w, ch(letter), Some(letter)));
    }
    assert!(
        press(&mut v, &mut w, named(NamedKey::Enter), None),
        "Enter creates from embedded surface"
    );
    let (bot, request, command) = match commands.try_recv().expect("a command went") {
        Command::Write {
            bot,
            request,
            command,
        } => (bot, request, *command),
        _ => panic!("a creation command"),
    };
    let BotCommand::CreateBotWithRole { config, .. } = &command else {
        panic!("the create form's command: {command:?}");
    };
    assert_eq!(config.name, "Scout");
    assert_eq!(config.avatar, Some(0));
    assert!(v.new_bot_deadline().is_some(), "waiting on owner answer");

    let mut made = crate::bots::tests::bot(bot, home, "Scout", false);
    made.config.avatar = config.avatar;
    let main_chat = made.main_chat;
    answers
        .send(Answer::Wrote {
            bot,
            request,
            result: Ok(BotResponse::Creation {
                creation: BotCreation {
                    request_id: request,
                    bot_id: bot,
                    home_workspace: home,
                    name: "Scout".into(),
                    stage: BotCreationStage::Completed,
                    phase: BotCreationPhase::RolePending,
                    reason: None,
                    retryable: false,
                    role_page: None,
                    role_page_unconfirmed: false,
                    folder_binding: None,
                    left_behind: None,
                    bot: Some(made),
                },
            }),
        })
        .expect("embedded end is open");
    assert!(v.maintain_new_bot());
    assert!(
        v.first_bot.embedded.borrow().is_none(),
        "embedded draft promoted"
    );
    assert_eq!(v.new_bot_deadline(), None);
    assert_eq!(v.tabs().len(), tabs + 1);
    let tab = v.tabs().active_tab();
    assert_eq!(tab.view.chat_id(), Some(main_chat), "its chat is in front");
    assert_eq!(tab.label, "Scout");
    assert!(!v.bots_empty_visible(), "a Bot tab is in front");
}

/// **One clock, one deadline, and none while nothing works.** With no Bot
/// working the window asks for no frame at all; with two working there is
/// one deadline, the start of the clock's next step, whichever face asks;
/// a Bot waiting on the person is not working; reduced motion and a hidden
/// roster both end the deadline.
#[test]
fn the_faces_share_one_deadline_and_ask_for_none_while_nothing_works() {
    let (mut v, _w) = on_bots();
    let (a, b, c) = (a_bot(&v, "Ada"), a_bot(&v, "Bo"), a_bot(&v, "Cy"));
    let rows: Vec<RosterBot> = [&a, &b, &c]
        .into_iter()
        .cloned()
        .map(RosterBot::from)
        .collect();
    listed(&mut v, rows.clone());
    // The grid starts at the first instant anything in the process asks it
    // about. Ask before taking `now`, so `now` is never before the grid.
    let step = Duration::from_millis(koru_draw::face::FACE_FRAME_MS);
    koru_draw::anim::next_cadence_step(Instant::now(), step);
    let now = Instant::now();

    assert!(!v.sync_bot_faces(now), "nothing works: nothing to repaint");
    assert!(!v.bot_faces().animating());
    assert_eq!(v.bot_faces_deadline(), None, "and no deadline at all");
    assert_eq!(v.bot_faces().deadline(now), None);

    // Ada and Bo have a reply running; Cy is waiting on the person.
    let activity = |bot: &koru_ai_core::bots::Bot, state| BotActivity {
        bot_id: bot.id,
        chat_id: bot.main_chat,
        state,
    };
    v.explore.bots_mut().activity_read_for_test(
        vec![
            activity(&a, BotActivityState::Running),
            activity(&b, BotActivityState::Running),
            activity(&c, BotActivityState::NeedsYou),
        ],
        false,
        now,
    );
    assert!(v.sync_bot_faces(now), "work began: repaint");
    let clock = v.bot_faces().clone();
    assert!(clock.animating());
    let due = clock.deadline(now).expect("a deadline while faces move");
    // The step is on the process's one cadence grid, so it starts after
    // `now` and no more than one step later; where inside that it falls
    // depends on what else in the process has used the grid.
    assert!(due > now && due <= now + step, "the start of the next step");
    assert_eq!(
        clock.deadline(due - Duration::from_nanos(1)),
        Some(due),
        "one deadline for the step, whenever it is asked"
    );
    assert!(
        v.bot_faces_deadline().is_some(),
        "and the window's is that one"
    );
    // Both working faces move, each from the same clock; the others rest.
    let later = now + Duration::from_secs(1);
    for row in &rows[..2] {
        assert_ne!(
            clock.pose(row.avatar, true, later),
            FacePose::STILL,
            "{}",
            row.name
        );
    }
    assert_eq!(clock.pose(rows[2].avatar, false, later), FacePose::STILL);
    // A pass at the deadline owes a repaint; one before it does not.
    assert!(!v.sync_bot_faces(due - Duration::from_nanos(1)));
    assert!(v.sync_bot_faces(due));

    // A Bot tab in front wears the same clock's pose: moving for Ada.
    assert!(v.open_bot_tab(rows[0].clone()));
    v.sync_bot_faces(later);
    let pose_of = |v: &MainView| match &v.tabs().active_tab().view {
        TabView::Bot(view) => view.face_pose(),
        _ => panic!("a Bot tab in front"),
    };
    assert_eq!(pose_of(&v), v.bot_faces().pose(rows[0].avatar, true, later));
    assert_ne!(pose_of(&v), FacePose::STILL);
    // Cy's tab: waiting on the person is not working.
    assert!(v.open_bot_tab(rows[2].clone()));
    v.sync_bot_faces(later);
    assert_eq!(pose_of(&v), FacePose::STILL);

    // Reduced motion: every face rests and nothing is asked for.
    v.reduced_motion = true;
    assert!(v.sync_bot_faces(later));
    assert_eq!(v.bot_faces_deadline(), None);
    assert_eq!(
        v.bot_faces().pose(rows[0].avatar, true, later),
        FacePose::STILL
    );
    v.reduced_motion = false;
    v.sync_bot_faces(later);
    assert!(v.bot_faces_deadline().is_some());

    // The roster hidden and no working Bot's tab in front: no deadline.
    v.explore.show_chats();
    v.sync_bot_faces(later);
    assert_eq!(
        v.bot_faces_deadline(),
        None,
        "no face of a working Bot is on screen"
    );
}

/// **The *New bot* surface's picked face moves by the window's one clock, and
/// stops when no *New bot* surface or working Bot is on screen.** Tested for
/// both the modal dialog and the embedded empty-Bots surface.
#[test]
fn the_dialogs_picked_face_moves_by_the_windows_clock_and_stops_with_it() {
    let (mut v, mut w) = on_bots();
    let existing = RosterBot::from(a_bot(&v, "Existing"));
    listed(&mut v, vec![existing]);
    assert!(!v.sync_bot_faces(Instant::now()));
    assert_eq!(v.bot_faces_deadline(), None, "nothing moves yet");

    assert!(v.open_new_bot_dialog());
    assert!(v.new_bot_open());
    assert!(v.bot_faces().animating(), "the clock runs from the open");
    let now = Instant::now();
    let due = v.bot_faces().deadline(now).expect("a deadline");
    assert!(
        due > now && due <= now + Duration::from_millis(koru_draw::face::FACE_FRAME_MS),
        "the start of the clock's next step"
    );
    assert!(v.bot_faces_deadline().is_some());

    let later = Instant::now() + Duration::from_secs(1);
    assert!(v.sync_bot_faces(later), "a step passed: repaint");
    let dialog = |v: &MainView| {
        v.first_bot
            .dialog
            .as_ref()
            .expect("the dialog")
            .poses_at(later)
    };
    let poses = dialog(&v);
    assert_eq!(
        poses[0],
        v.bot_faces().pose(0, true, later),
        "the picked face, in the window clock's pose"
    );
    assert_ne!(poses[0], FacePose::STILL);
    assert!(
        poses[1..].iter().all(|pose| *pose == FacePose::STILL),
        "every other face rests"
    );
    // One wake-up per step, however often the window is asked.
    assert!(
        !v.sync_bot_faces(later),
        "the same step: nothing to repaint"
    );
    let next = v.bot_faces().deadline(later).expect("a deadline");
    assert_eq!(
        v.bot_faces().deadline(next - Duration::from_nanos(1)),
        Some(next)
    );

    // Reduced motion: no deadline, and the picked face rests.
    v.reduced_motion = true;
    assert!(v.sync_bot_faces(later));
    assert_eq!(v.bot_faces_deadline(), None);
    assert!(dialog(&v).iter().all(|pose| *pose == FacePose::STILL));
    v.reduced_motion = false;
    assert!(v.sync_bot_faces(later));
    assert!(v.bot_faces_deadline().is_some());
    assert_ne!(dialog(&v)[0], FacePose::STILL);

    // Closed: the clock stops, and nothing is asked for.
    assert!(press(&mut v, &mut w, named(NamedKey::Escape), None));
    assert!(!v.new_bot_open());
    assert!(v.sync_bot_faces(later), "the clock stopped: repaint");
    assert!(!v.bot_faces().animating());
    assert_eq!(v.bot_faces_deadline(), None, "no wake-up once it is closed");
    assert!(!v.sync_bot_faces(later + Duration::from_secs(1)));

    // Embedded empty-Bots surface: animates its picked face while visible,
    // and stops when another navigator view replaces it.
    listed(&mut v, Vec::new());
    assert!(v.bots_empty_visible());
    let emb_start = later + Duration::from_secs(2);
    assert!(v.sync_bot_faces(emb_start));
    assert!(v.bot_faces().animating());
    let emb_later = emb_start + Duration::from_secs(1);
    assert!(v.sync_bot_faces(emb_later));
    let emb_poses = v
        .first_bot
        .embedded
        .borrow()
        .as_ref()
        .expect("embedded surface")
        .0
        .poses_at(emb_later);
    assert_ne!(emb_poses[0], FacePose::STILL);
    assert!(emb_poses[1..].iter().all(|pose| *pose == FacePose::STILL));
    v.explore.show_chats();
    assert!(!v.bots_empty_visible());
    assert!(v.sync_bot_faces(emb_later));
    assert!(!v.bot_faces().animating());
    assert_eq!(v.bot_faces_deadline(), None);
}

#[cfg(all(windows, feature = "cloud-bot-preview"))]
#[test]
fn one_cloud_check_per_window_with_an_in_app_result() {
    let (mut v, _w) = on_bots();
    assert!(v.begin_cloud_check(Ok("test".into())));
    assert!(!v.begin_cloud_check(Ok("duplicate".into())));
    assert!(v.toast.as_ref().unwrap().0.message().contains("Reserving"));
    assert!(v.maintain_bot_roster_actions());
    assert!(v.cloud_check.is_none());
    assert!(
        v.toast
            .as_ref()
            .unwrap()
            .0
            .message()
            .contains("Could not start")
    );
    assert!(!v.maintain_cloud_check());
}

#[cfg(all(windows, feature = "cloud-bot-preview"))]
#[test]
fn bulk_return_confirms_scope_and_stops_after_a_failed_bot() {
    use crate::cloud_desktop::routes::Routes;
    use crate::mainview::cloud_setup::{Check, Progress, Stage};
    let (mut v, _) = on_bots();
    let alpha = a_bot(&v, "Alpha");
    let beta = a_bot(&v, "Beta");
    let local = a_bot(&v, "Already local");
    let foreign =
        crate::bots::tests::bot(BotId::mint(), WorkspaceId::new(), "Other workspace", false);
    let ids = [alpha.id.as_uuid(), beta.id.as_uuid(), foreign.id.as_uuid()];
    listed(
        &mut v,
        vec![alpha.into(), local.into(), foreign.into(), beta.into()],
    );
    v.cloud_watch.routes = Routes::shared_fixture(uuid::Uuid::new_v4(), &ids);
    let action = MenuAction::MoveAllBots { local: true };
    assert!(v.choose_bot_roster_action(None, action));
    assert_eq!(
        v.confirm.as_ref().unwrap().0.title(),
        "Move 2 bots to this device?"
    );
    assert!(v.settle_confirm(false));
    assert!(v.cloud_check.is_none());
    assert!(v.choose_bot_roster_action(None, action));
    assert!(v.settle_confirm(true));
    for (id, stage) in [(ids[0], Stage::ChatStopped), (ids[1], Stage::ChatFailed)] {
        let Some(Check::Startup { bot, receiver, .. }) = &mut v.cloud_check else {
            panic!("expected a return")
        };
        assert_eq!(*bot, Some(id));
        let (send, events) = std::sync::mpsc::channel();
        *receiver = events;
        send.send(Progress::Stage(stage)).unwrap();
        assert!(v.maintain_cloud_check());
    }
    assert!(v.cloud_check.is_none());
    assert!(!v.chat_connected(ids[0]));
    assert!(v.chat_connected(ids[1]) && v.chat_connected(ids[2]));
    assert!(
        v.toast
            .as_ref()
            .unwrap()
            .0
            .message()
            .contains("Stopped at Beta. 1 of 2 moved.")
    );
    assert!(v.choose_bot_roster_action(None, action));
    assert_eq!(
        v.confirm.as_ref().unwrap().0.title(),
        "Move 1 bot to this device?"
    );
}

#[cfg(all(windows, feature = "cloud-bot-preview"))]
#[test]
fn existing_pod_move_and_checkout_test_are_separate_actions() {
    use crate::cloud_desktop::routes::Routes;
    use crate::mainview::trash::ConfirmSubject;
    let (mut v, _w) = on_bots();
    let bot = a_bot(&v, "Scout");
    let id = bot.id;
    listed(&mut v, vec![RosterBot::from(bot)]);
    v.account_state.stage = koru_agent_wire::AccountStage::SignedIn;
    v.account_state.active_account_id = Some(uuid::Uuid::new_v4().to_string());
    v.cloud_watch.routes = Routes::account_pod_fixture();
    assert!(v.testing_bot_plans());
    assert!(v.choose_bot_roster_action(Some(id), MenuAction::TestPodCheckout));
    assert!(matches!(
        v.confirm,
        Some((_, ConfirmSubject::TestBotPlan(_)))
    ));
    assert!(v.bot_roster_action.is_none());
    assert!(v.settle_confirm(false));
    assert!(v.choose_bot_roster_action(Some(id), MenuAction::RouteGrokChat));
    assert!(v.confirm.is_none() && v.cloud_check.is_none());
    assert!(
        matches!(v.bot_roster_action, Some((selected, _, MenuAction::RouteGrokChat)) if selected == id)
    );
}

#[cfg(all(windows, feature = "cloud-bot-preview"))]
#[test]
fn only_the_connected_bot_offers_move_local_until_confirmed_shutdown() {
    use crate::mainview::cloud_setup::{Check, Progress, Stage};
    let (mut v, _) = on_bots();
    let bot = BotId::mint().as_uuid();
    assert!(v.chat_move_enabled(bot, MenuAction::RouteGrokChat));
    assert_eq!(v.cloud_menu_refusal(bot, "agent-grok"), None);
    assert!(
        v.cloud_menu_refusal(bot, "agent-kimi")
            .unwrap()
            .contains("does not yet support moving to a Pod")
    );
    let (send, receiver) = std::sync::mpsc::channel();
    v.cloud_check = Some(Check::Startup {
        receiver,
        signin: None,
        resume: None,
        bot: Some(bot),
    });
    assert!(!v.chat_move_enabled(bot, MenuAction::RouteGrokChat));
    assert!(
        v.cloud_menu_refusal(BotId::mint().as_uuid(), "agent-grok")
            .unwrap()
            .contains("finish")
    );
    send.send(Progress::Stage(Stage::ChatReady)).unwrap();
    assert!(v.maintain_cloud_check());
    assert_eq!(v.cloud_menu_refusal(bot, "agent-grok"), None);
    assert!(v.chat_move_enabled(bot, MenuAction::MoveLocal));
    assert!(!v.chat_move_enabled(bot, MenuAction::RouteGrokChat));
    let other = BotId::mint().as_uuid();
    assert!(!v.chat_move_enabled(other, MenuAction::RouteGrokChat));
    assert!(!v.move_chat_local(other));
    assert!(v.move_chat_local(bot));
    assert!(!v.move_chat_local(bot));
    assert!(v.maintain_cloud_check());
    assert!(v.chat_move_enabled(bot, MenuAction::MoveLocal));
    assert!(v.chat_move_enabled(bot, MenuAction::ControlCloud));
    assert!(!v.chat_move_enabled(other, MenuAction::ControlCloud));
    let (send, receiver) = std::sync::mpsc::channel();
    v.cloud_check = Some(Check::Startup {
        receiver,
        signin: None,
        resume: None,
        bot: Some(bot),
    });
    send.send(Progress::Stage(Stage::ChatStopped)).unwrap();
    assert!(v.maintain_cloud_check());
    assert!(v.chat_move_enabled(bot, MenuAction::RouteGrokChat));
}

#[test]
#[cfg(all(windows, feature = "cloud-bot-preview"))]
fn returning_one_of_two_cloud_bots_leaves_the_other_available() {
    use crate::cloud_desktop::routes::Routes;
    use crate::mainview::cloud_setup::{Check, Progress, Stage};
    let (mut v, _) = on_bots();
    let owner = uuid::Uuid::new_v4();
    let alpha = BotId::mint().as_uuid();
    let beta = BotId::mint().as_uuid();
    let gamma = BotId::mint().as_uuid();
    v.cloud_watch.routes = Routes::shared_fixture(owner, &[]);
    for (id, stage) in [
        (Some(alpha), Stage::ChatReady),
        (Some(beta), Stage::ChatReady),
        (Some(alpha), Stage::Opened),
        (None, Stage::ChatStopped),
        (Some(alpha), Stage::ChatStopped),
    ] {
        let (send, receiver) = std::sync::mpsc::channel();
        v.cloud_check = Some(Check::Startup {
            receiver,
            signin: None,
            resume: None,
            bot: id,
        });
        send.send(Progress::Stage(stage)).unwrap();
        assert!(v.maintain_cloud_check());
        if stage == Stage::ChatReady {
            // An acknowledgement can arrive before the placement watcher
            // observes the new Bot's distinct owner-bound connection.
            assert!(!v.chat_move_enabled(gamma, MenuAction::RouteGrokChat));
            if id == Some(alpha) {
                v.cloud_watch.routes = Routes::shared_fixture(owner, &[alpha]);
                assert!(v.chat_move_enabled(beta, MenuAction::RouteGrokChat));
            } else {
                assert!(!v.chat_move_enabled(beta, MenuAction::ControlCloud));
                v.cloud_watch.routes = Routes::shared_fixture(owner, &[alpha, beta]);
            }
            assert!(v.chat_move_enabled(gamma, MenuAction::RouteGrokChat));
            assert_eq!(v.cloud_menu_refusal(gamma, "agent-grok"), None);
        }
        if v.chat_connected(beta) {
            assert!(v.chat_move_enabled(beta, MenuAction::ControlCloud));
        }
        if id.is_none() {
            assert!(v.chat_connected(alpha) && v.chat_connected(beta));
        }
    }
    assert!(!v.chat_connected(alpha));
    assert!(v.chat_connected(beta));
    assert!(!v.chat_move_enabled(alpha, MenuAction::ControlCloud));
    assert!(v.chat_move_enabled(beta, MenuAction::MoveLocal));
}

#[test]
fn the_bots_menu_exposes_show_archived_as_a_single_checked_item() {
    let (mut v, _) = on_bots();
    for on in [false, true, false] {
        v.explore.bots_mut().request_menu((40.0, 60.0));
        assert!(v.maintain_bot_roster_actions());
        let nodes = all_nodes(&v);
        let mut toggles = nodes.iter().filter(|n| n.role == Role::MenuItemCheckBox);
        let item = toggles.next().expect("Show archived");
        assert!(toggles.next().is_none());
        assert_eq!(
            item.toggled,
            Some(if on {
                accesskit::Toggled::True
            } else {
                accesskit::Toggled::False
            })
        );
        assert_eq!(
            item.label.as_deref(),
            Some(MenuAction::BotArchived(on).label().as_ref())
        );
        assert!(v.choose_bot_roster_action(None, MenuAction::BotArchived(on)));
    }
}

/// **The Bots header `…` menu opens the Trash**, where trashed Bots are listed
/// with their Restore, and no Trash row is pinned at the foot of the Bots
/// column.
#[test]
fn the_bots_menu_opens_the_trash_from_the_bots_column() {
    for empty in [false, true] {
        let (mut v, w) = on_bots();
        // With Bots listed, and with none left — every one trashed.
        let bots = if empty {
            vec![]
        } else {
            vec![RosterBot::from(a_bot(&v, "Scout"))]
        };
        listed(&mut v, bots);
        v.refresh_explore(&w.ws, true);
        assert_eq!(v.bots_empty_visible(), empty, "the empty Bots view is up");
        let area = v.explore_area();
        assert!(
            v.explore.footer_rects(area).is_empty(),
            "no pinned Trash footer in the Bots column (empty roster: {empty})"
        );
        // Open the Bots `…` menu and choose Trash.
        let anchor = v.explore.bots_menu_anchor(area, None);
        v.explore.bots_mut().request_menu(anchor);
        v.maintain_bot_roster_actions();
        let menu = v.menu.as_ref().expect("the Bots header menu is open");
        assert!(menu.items().contains(&MenuAction::BotRooms));
        assert!(
            v.item_is_enabled(menu, MenuAction::BotRooms),
            "Rooms are reachable with an empty roster too"
        );
        assert!(
            menu.items().contains(&MenuAction::OpenTrash),
            "Trash is offered in the Bots menu (empty roster: {empty})"
        );
        assert!(
            v.item_is_enabled(menu, MenuAction::OpenTrash),
            "Trash is enabled in the Bots menu (empty roster: {empty})"
        );
        assert!(v.run_menu_action(MenuSubject::BotRoster { bot: None }, MenuAction::OpenTrash));
        assert!(
            matches!(v.tabs().active_tab().view, TabView::Trash(_)),
            "the Trash is in front (empty roster: {empty})"
        );
        assert!(
            !v.bots_empty_visible(),
            "and not hidden under the empty Bots view (empty roster: {empty})"
        );
    }
}

/// **Bots compact avatar-rail mode**: dragging the sidebar narrower than 300 px
/// snaps into a narrow avatar rail in Bots mode only, dragging back out jumps
/// to full width, switching to another view restores full width, and avatar
/// tiles still open, right-click and show hover tooltips.
#[test]
fn bots_pane_snaps_to_avatar_rail_below_300_and_expands_back() {
    use crate::mainview::layout::{
        BOTS_RAIL_EXPAND_W, BOTS_RAIL_PANE_W, BOTS_RAIL_SNAP_W, BOTS_RAIL_W, SIDEBAR_MIN_W,
    };

    let (mut v, mut w) = on_bots();
    v.sidebar.set_immediately(true);
    v.relayout();
    let scout = a_bot(&v, "Scout");
    let writer = a_bot(&v, "Writer");
    listed(
        &mut v,
        vec![RosterBot::from(scout.clone()), RosterBot::from(writer)],
    );
    v.refresh_explore(&w.ws, true);

    // Dragging below 300 px in Bots mode snaps to the compact avatar rail.
    let grip = v.sidebar_grip();
    View::mouse_down(
        &mut v,
        &mut w.ws,
        grip.x + grip.w * 0.5,
        grip.y + 80.0,
        false,
    );
    assert!(v.set_sidebar_width(BOTS_RAIL_SNAP_W - 10.0));
    assert_eq!(v.sidebar_full_width(), BOTS_RAIL_W);
    assert_eq!(v.sidebar_rect().w, BOTS_RAIL_W);
    View::mouse_up(&mut v, &mut w.ws);
    assert_eq!(v.regions.sidebar.w, BOTS_RAIL_W);
    assert_eq!(v.explore_area().w, BOTS_RAIL_PANE_W);
    assert!(v.explore.showing_bots_rail(v.explore_area()));

    // Hovering and clicking an avatar tile in rail mode works and shows a tooltip.
    let area = v.explore_area();
    let tile = v
        .explore
        .bots()
        .with_input_frame(
            v.explore.above_footer(area),
            area.y + koru_draw::theme::CAPTION_H + crate::panes::sidebar::apps_rail::PAD_TOP,
            |_, frame| {
                frame
                    .node(crate::bots::roster::row_key(scout.id))
                    .map(|n| n.rect)
            },
        )
        .expect("Scout avatar tile is laid out in rail mode");
    let (tx, ty) = (tile.x + tile.w * 0.5, tile.y + tile.h * 0.5);
    let tip = v
        .explore
        .bots_rail_tooltip(area, tx, ty)
        .expect("hovering an avatar in rail mode produces a tooltip");
    assert_eq!(tip.2, "Scout");

    // The `+` button sits at the bottom of the rail, shows a tooltip, and
    // triggers bot creation on click.
    let add_rect = v
        .explore
        .bots()
        .with_input_frame(
            v.explore.above_footer(area),
            area.y + koru_draw::theme::CAPTION_H + crate::panes::sidebar::apps_rail::PAD_TOP,
            |_, frame| frame.node(crate::bots::roster::CREATE).map(|n| n.rect),
        )
        .expect("add-bot `+` button is laid out at the bottom of the rail");
    assert!(
        add_rect.y > tile.y + tile.h,
        "add button sits below the avatar list: {add_rect:?} vs {tile:?}"
    );
    let (ax, ay) = (add_rect.x + add_rect.w * 0.5, add_rect.y + add_rect.h * 0.5);
    let add_tip = v
        .explore
        .bots_rail_tooltip(area, ax, ay)
        .expect("hovering the rail `+` button produces a tooltip");
    assert_eq!(
        add_tip.2,
        koru_i18n::t(crate::format::lang(), koru_i18n::Key::BotsCreate)
    );
    assert!(
        v.explore
            .bots_mut()
            .press_unfinished(crate::bots::roster::CREATE)
    );
    assert!(v.explore.bots_mut().take_wants_create());

    // Switching to Documents restores the full sidebar width; returning to Bots
    // restores the rail width.
    v.show_navigator(crate::panes::explore::NavigatorMode::Library);
    assert_eq!(v.regions.sidebar.w, SIDEBAR_MIN_W);
    assert!(!v.explore.showing_bots_rail(v.explore_area()));
    // In Documents mode, dragging below 300 px stays clamped at SIDEBAR_MIN_W.
    v.set_sidebar_width(200.0);
    v.commit_sidebar_width();
    assert_eq!(v.regions.sidebar.w, SIDEBAR_MIN_W);

    v.show_navigator(crate::panes::explore::NavigatorMode::Bots);
    assert_eq!(v.regions.sidebar.w, BOTS_RAIL_W);
    assert!(v.explore.showing_bots_rail(v.explore_area()));

    // Expanding out of rail mode jumps back to SIDEBAR_MIN_W once past the
    // expand threshold, without snapping before it.
    let rail_grip = v.sidebar_grip();
    View::mouse_down(
        &mut v,
        &mut w.ws,
        rail_grip.x + rail_grip.w * 0.5,
        rail_grip.y + 80.0,
        false,
    );
    v.set_sidebar_width(BOTS_RAIL_EXPAND_W - 10.0);
    assert_eq!(
        v.sidebar_full_width(),
        BOTS_RAIL_W,
        "small wiggle stays in rail"
    );
    assert!(v.set_sidebar_width(BOTS_RAIL_EXPAND_W + 5.0));
    assert_eq!(
        v.sidebar_full_width(),
        SIDEBAR_MIN_W,
        "expanding past threshold jumps back to full minimum width"
    );
    View::mouse_up(&mut v, &mut w.ws);
    assert_eq!(v.regions.sidebar.w, SIDEBAR_MIN_W);
    assert!(!v.explore.showing_bots_rail(v.explore_area()));
}

#[test]
fn selecting_a_tab_dismisses_the_empty_bots_surface_until_bots_is_chosen_again() {
    let (mut v, _w) = on_bots();
    listed(&mut v, Vec::new());
    v.tabs_mut().push(Tab::welcome());
    assert!(v.bots_empty_visible());

    // Switching to another tab dismisses the embedded New bot surface.
    assert!(v.select(0));
    assert!(!v.bots_empty_visible());
    assert!(v.explore.showing_bots(), "Bots sidebar stays open");

    // Re-selecting Bots brings the embedded New bot surface back.
    assert!(v.show_navigator(crate::panes::explore::NavigatorMode::Bots));
    assert!(v.bots_empty_visible());

    // Clicking the already-active tab also dismisses it so the tab is reachable.
    let active = v.tabs().active();
    assert!(v.select(active));
    assert!(!v.bots_empty_visible());
}

#[test]
fn multi_select_bots_menu_toggles_routines_and_starts_room_with_selected_subset() {
    use crate::bots::link::{Answer, BotRoutineCounts, BotsLink, Command};
    let (mut v, _) = on_bots();
    let alpha = a_bot(&v, "Alpha");
    let beta = a_bot(&v, "Beta");
    let gamma = a_bot(&v, "Gamma");
    let (a, b, c) = (alpha.id, beta.id, gamma.id);
    let workspace = alpha.home_workspace;
    let (link, commands, answers) = BotsLink::test_pair();
    v.explore.bots_mut().set_link_for_test(link);
    v.explore
        .bots_mut()
        .inbox_fixture(workspace, vec![], vec![], vec![alpha, beta, gamma], 0);
    v.explore.bots_mut().enable_rooms_for_test();
    v.explore.bots_mut().set_multi_routine_counts_for_test(vec![
        (
            a,
            BotRoutineCounts {
                active: 2,
                paused: 0,
            },
        ),
        (
            b,
            BotRoutineCounts {
                active: 0,
                paused: 1,
            },
        ),
    ]);

    let subject = MenuSubject::BotSelection { bots: vec![a, b] };
    let items = v.bot_selection_items(&[a, b]);
    let menu = crate::mainview::context_menu::ContextMenu::new(
        &mut v.engine,
        subject.clone(),
        (10., 10.),
        items,
    );
    assert!(v.item_is_enabled(&menu, MenuAction::BotsStartRoom));
    assert!(v.item_is_enabled(
        &menu,
        MenuAction::SetSelectedRoutines {
            enabled: true,
            count: 1
        }
    ));
    assert!(v.item_is_enabled(
        &menu,
        MenuAction::SetSelectedRoutines {
            enabled: false,
            count: 2
        }
    ));

    // Pause routines sends SetBotsRoutinesEnabled for [a, b] only and shows a toast.
    assert!(v.run_menu_action(
        subject.clone(),
        MenuAction::SetSelectedRoutines {
            enabled: false,
            count: 2
        }
    ));
    let seq = match commands.try_recv().expect("bulk routine command") {
        Command::SetBotsRoutinesEnabled { seq, bots, enabled } => {
            assert_eq!(bots, vec![a, b]);
            assert!(!enabled);
            seq
        }
        _ => panic!("expected SetBotsRoutinesEnabled"),
    };
    answers
        .send(Answer::BotsRoutinesToggled {
            seq,
            bots: vec![a, b],
            enabled: false,
            updated: 2,
            failed: 0,
            counts: vec![
                (
                    a,
                    BotRoutineCounts {
                        active: 0,
                        paused: 2,
                    },
                ),
                (
                    b,
                    BotRoutineCounts {
                        active: 0,
                        paused: 1,
                    },
                ),
            ],
        })
        .unwrap();
    assert!(v.explore.bots_mut().maintain());
    assert!(v.maintain_bot_roster_actions());
    assert_eq!(v.toast.as_ref().unwrap().0.message(), "Paused 2 routines.");
    // Active routines are now 0 so Pause routines disables while Enable stays enabled.
    assert!(!v.item_is_enabled(
        &menu,
        MenuAction::SetSelectedRoutines {
            enabled: false,
            count: 0
        }
    ));
    assert!(v.item_is_enabled(
        &menu,
        MenuAction::SetSelectedRoutines {
            enabled: true,
            count: 3
        }
    ));

    // Start room opens RoomForm with strictly the selected [a, b] (not c).
    assert!(v.run_menu_action(subject, MenuAction::BotsStartRoom));
    let form = v.explore.bots().room_form().expect("room form opened");
    assert_eq!(form.selected_bots(), &[a, b]);
    assert_eq!(form.lead_bot(), Some(a));
    assert!(!form.selected_bots().contains(&c));
}

#[cfg(all(windows, feature = "cloud-bot-preview"))]
#[test]
fn multi_select_cloud_moves_scope_to_selected_eligible_subset() {
    use crate::cloud_desktop::routes::Routes;
    use crate::mainview::cloud_setup::{Check, Progress, Stage};
    let (mut v, _) = on_bots();
    let cloud_selected = a_bot(&v, "Cloud Selected");
    let cloud_unselected = a_bot(&v, "Cloud Unselected");
    let local_selected = a_bot(&v, "Local Selected");
    let (cs, cu, ls) = (cloud_selected.id, cloud_unselected.id, local_selected.id);
    listed(
        &mut v,
        vec![
            cloud_selected.into(),
            cloud_unselected.into(),
            local_selected.into(),
        ],
    );
    v.cloud_watch.routes =
        Routes::shared_fixture(uuid::Uuid::new_v4(), &[cs.as_uuid(), cu.as_uuid()]);

    let selected = vec![cs, ls];
    let subject = MenuSubject::BotSelection {
        bots: selected.clone(),
    };
    let items = v.bot_selection_items(&selected);
    assert!(items.contains(&MenuAction::MoveSelectedBots {
        local: true,
        count: 1
    }));
    assert!(items.contains(&MenuAction::MoveSelectedBots {
        local: false,
        count: 1
    }));

    // Moving selected bots to this device confirms only the 1 selected cloud bot,
    // leaving the unselected cloud bot untouched.
    assert!(v.run_menu_action(
        subject,
        MenuAction::MoveSelectedBots {
            local: true,
            count: 1
        }
    ));
    assert_eq!(
        v.confirm.as_ref().unwrap().0.title(),
        "Move 1 bot to this device?"
    );
    assert!(v.settle_confirm(true));
    let Some(Check::Startup { bot, receiver, .. }) = &mut v.cloud_check else {
        panic!("expected startup check for selected cloud bot");
    };
    assert_eq!(*bot, Some(cs.as_uuid()));
    let (send, events) = std::sync::mpsc::channel();
    *receiver = events;
    send.send(Progress::Stage(Stage::ChatStopped)).unwrap();
    assert!(v.maintain_cloud_check());
    assert!(!v.chat_connected(cs.as_uuid()));
    assert!(v.chat_connected(cu.as_uuid()));
}

#[test]
fn new_bot_sign_in_and_update_reuse_shared_flows_and_reopen_after_terminal() {
    use koru_agent_wire::{
        AgentCliChoice, AgentCliReport, AgentCliRow, AgentCliStage, FromShell, Request,
    };

    let (mut v, _w) = on_bots();
    let existing = a_bot(&v, "Existing");
    listed(&mut v, vec![RosterBot::from(existing)]);
    crate::agent_sign_in::set_test_state("grok", None);

    // 1. Background browser sign-in for Grok keeps the New bot modal open.
    assert!(v.open_new_bot_dialog());
    assert!(v.new_bot_open());
    assert!(v.settle_new_bot(Outcome::SignInAgent("grok".into())));
    assert!(
        v.new_bot_open(),
        "background browser sign-in keeps modal open"
    );
    assert!(crate::agent_sign_in::view("grok").signing_in);
    assert!(v.settle_new_bot(Outcome::CancelAgentSignIn("grok".into())));
    assert!(!crate::agent_sign_in::view("grok").signing_in);

    // 2. Interactive CLI sign-in (OpenCode) parks the modal, opens the sign-in
    //    terminal tab, and reopens the modal once that terminal finishes.
    let tabs_before = v.tabs().len();
    assert!(v.settle_new_bot(Outcome::SignInAgent("opencode".into())));
    assert!(
        !v.new_bot_open(),
        "modal parks while terminal sign-in is visible"
    );
    assert!(v.first_bot.parked.is_some());
    assert_eq!(
        v.first_bot.terminal_return.as_deref(),
        Some("sign-in:opencode")
    );
    assert_eq!(v.tabs().len(), tabs_before + 1);
    let idx = v.tabs().active();
    assert!(v.close(idx));
    assert!(v.watch_agent_installs(&[]));
    assert!(
        v.new_bot_open(),
        "modal returns once sign-in terminal finishes"
    );

    // 3. CLI update through koru-cli-updates sends AgentCliChoice::Update and keeps modal open.
    let (feed, queue) = crate::agent::AgentCliFeed::for_test(AgentCliReport {
        checked: true,
        clis: vec![AgentCliRow {
            id: "grok".into(),
            name: "Grok".into(),
            installed: "1.0.100".into(),
            latest: "1.0.116".into(),
            stage: AgentCliStage::Available,
            message: None,
            detail: None,
        }],
    });
    v.agent_clis = feed;
    assert!(v.settle_new_bot(Outcome::UpdateAgent("grok".into())));
    assert!(v.new_bot_open(), "koru-cli-updates update keeps modal open");
    assert!(v.agent_cli_updating("grok"));
    let sent: Vec<Request> = queue
        .try_iter()
        .map(|FromShell::Request { body, .. }| body)
        .collect();
    assert_eq!(
        sent,
        [Request::AgentCliChoice {
            choice: AgentCliChoice::Update { id: "grok".into() }
        }]
    );

    // 4. Before koru-cli-updates finishes its initial startup check, Update queues CheckNow
    //    and dispatches Update automatically once the checked report lands.
    let (unchecked_feed, unchecked_queue) = crate::agent::AgentCliFeed::for_test(AgentCliReport {
        checked: false,
        clis: Vec::new(),
    });
    v.agent_clis = unchecked_feed;
    assert!(v.settle_new_bot(Outcome::UpdateAgent("codex".into())));
    assert!(v.agent_cli_updating("codex"));
    let first_sent: Vec<Request> = unchecked_queue
        .try_iter()
        .map(|FromShell::Request { body, .. }| body)
        .collect();
    assert_eq!(
        first_sent,
        [Request::AgentCliChoice {
            choice: AgentCliChoice::CheckNow
        }]
    );
    let (checked_feed, checked_queue) = crate::agent::AgentCliFeed::for_test(AgentCliReport {
        checked: true,
        clis: vec![AgentCliRow {
            id: "codex".into(),
            name: "Codex".into(),
            installed: "0.100.0".into(),
            latest: "0.166.0".into(),
            stage: AgentCliStage::Available,
            message: None,
            detail: None,
        }],
    });
    v.agent_clis = checked_feed;
    assert!(v.drain_pending_agent_cli_updates());
    let drained_sent: Vec<Request> = checked_queue
        .try_iter()
        .map(|FromShell::Request { body, .. }| body)
        .collect();
    assert_eq!(
        drained_sent,
        [Request::AgentCliChoice {
            choice: AgentCliChoice::Update { id: "codex".into() }
        }]
    );

    // 5. CLI not tracked by koru-cli-updates (Antigravity) falls back to its tracked terminal
    //    update tab, parks the modal, and reopens it when done.
    let tabs_before = v.tabs().len();
    assert!(v.settle_new_bot(Outcome::UpdateAgent("antigravity".into())));
    assert!(!v.new_bot_open());
    assert_eq!(
        v.first_bot.terminal_return.as_deref(),
        Some("update:antigravity")
    );
    assert_eq!(v.tabs().len(), tabs_before + 1);
    assert!(v.terminal_agent_update_running("antigravity"));
    let idx = v.tabs().active();
    assert!(v.close(idx));
    assert!(v.watch_agent_installs(&[]));
    assert!(
        v.new_bot_open(),
        "modal returns once update terminal finishes"
    );

    crate::agent_sign_in::set_test_state("grok", None);
}

#[cfg(all(windows, feature = "cloud-bot-preview"))]
#[test]
fn confirm_modal_hover_works_over_embedded_new_bot() {
    let (mut v, _) = on_bots();
    listed(&mut v, vec![]);
    assert!(v.bots_empty_visible());
    v.account_state.stage = koru_agent_wire::AccountStage::SignedOut;
    assert!(v.settle_bots_empty(Outcome::ChooseCloud));
    assert!(matches!(
        v.confirm,
        Some((_, crate::mainview::ConfirmSubject::SignInForCloudMove))
    ));

    let google_rect = {
        let dialog = &v.confirm.as_ref().unwrap().0;
        let controls = dialog.option_controls(&mut v.engine, v.viewport);
        controls[0].2
    };
    let (gx, gy) = (
        google_rect.x + google_rect.w * 0.5,
        google_rect.y + google_rect.h * 0.5,
    );
    // Moving over the Sign in modal's Google button must hit the modal rather
    // than being swallowed by the embedded New bot surface underneath.
    assert!(v.mouse_move(gx, gy));
    assert_eq!(
        v.confirm.as_ref().unwrap().0.cursor(),
        koru_ui::cursor::PRESS
    );
}

#[cfg(all(windows, feature = "cloud-bot-preview"))]
#[test]
fn pod_subscription_modal_offers_subscribe_and_view_plans() {
    use koru_workspace_host::PaneRequest;

    let (mut v, _) = on_bots();
    assert!(v.offer_pod_plans(BotId::mint()));
    let (title, body, answers) = {
        let dialog = &v.confirm.as_ref().unwrap().0;
        (
            dialog.title().to_owned(),
            dialog.body().to_owned(),
            dialog.answers(&mut v.engine, v.viewport),
        )
    };
    assert_eq!(title, "Subscribe to a Koru Pod");
    assert!(
        !body.contains('$'),
        "desktop prompt should not hardcode prices"
    );
    assert!(
        answers
            .iter()
            .any(|(o, label, _)| *o == koru_ui::confirm::Outcome::Confirm && label == "Subscribe")
    );
    assert!(answers.iter().any(|(o, label, _)| {
        *o == koru_ui::confirm::Outcome::Alternative && label == "View plans"
    }));

    assert!(v.settle_confirm_outcome(koru_ui::confirm::Outcome::Alternative));
    let opened = std::iter::from_fn(|| v.take_pane_request())
        .find(|r| matches!(r, PaneRequest::OpenWebsite(url) if url.ends_with("/pricing")));
    assert!(opened.is_some(), "expected View plans to open /pricing");
}

#[cfg(all(windows, feature = "cloud-bot-preview"))]
#[test]
fn cloud_choice_skips_checkout_prompt_when_account_has_pod() {
    let (mut v, _) = on_bots();
    listed(&mut v, vec![]);
    assert!(v.bots_empty_visible());
    v.account_state.stage = koru_agent_wire::AccountStage::SignedIn;
    v.account_state.active_account_id = Some(uuid::Uuid::new_v4().to_string());

    assert!(v.ensure_bots_empty());
    assert!(v.settle_bots_empty(Outcome::ChooseCloud));
    assert!(
        v.first_bot
            .embedded
            .borrow()
            .as_ref()
            .is_some_and(|(d, _)| d.cloud && d.checkout),
        "signed-in user without Pods sees the subscribe prompt"
    );

    v.cloud_watch.routes.set_pods_for_test(
        &v.account_state,
        vec![koru_agent_wire::BotPod {
            id: uuid::Uuid::new_v4().to_string(),
            bots: vec![],
            status: "online".into(),
            name: "Koru Pod".into(),
            region: "us".into(),
            desktop: false,
            hosted_count: Some(0),
            hosted_limit: Some(12),
            active_limit: Some(2),
            active_now: Some(0),
            queued_now: Some(0),
            desktop_count: None,
            desktop_limit: None,
            disk_gb: Some(4),
            disk_free_mb: Some(3729),
        }],
    );
    assert!(v.maintain_new_bot());
    assert!(
        v.first_bot
            .embedded
            .borrow()
            .as_ref()
            .is_some_and(|(d, _)| d.cloud && !d.checkout),
        "once a Pod is present, the subscribe prompt clears automatically"
    );
}
