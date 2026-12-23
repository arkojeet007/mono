// SPDX-License-Identifier: MPL-2.0

//! The window's half of inline objects: a chat started from a paragraph,
//! what a chat link says, and where one opens.
//!
//! A pasted `koru://chat/…` link is not an object and keeps its own rules,
//! pinned in `mainview/bots/tests.rs`
//! (`a_chat_link_opens_by_its_label_for_every_combination_of_ai_and_agents`):
//! with Koru AI off and agents on, a link to a Bot's conversation still
//! opens its Bot's tab.

use koru_ai_ui::ChatId;
use koru_core::attributes::chat_object;
use koru_core::node::Node;
use koru_core::schema::Parent;
use koru_core::{DocumentId, WorkspaceId};
use koru_editor::components::entity_picker::NEW_CHAT;
use koru_editor::view_state::ObjectRef;
use koru_editor::{Editing, OpenWhere, Reference};
use koru_features::Features;
use koru_i18n::{Key, t};
use koru_ui::place_chooser::Place;
use koru_workspace::Workspace;
use koru_workspace_host::View;

use crate::bots::link::{Answer, BotsLink, Command, Failure};
use crate::mainview::MainView;
use crate::mainview::harness::*;
use crate::mainview::tab::TabView;

const AI_OFF: Features = Features {
    ai: false,
    ..Features::ALL_ON
};

/// A page in front that the window knows the document and the home of — what
/// a page opened from a workspace has, and the bare fixture does not.
fn on_a_stored_page() -> (MainView, Workspace) {
    let (mut v, w) = on_document();
    let tab = v.tabs_mut().active_mut();
    tab.document = Some(DocumentId::new());
    tab.home = Some(WorkspaceId::new());
    (v, w)
}

/// Put a chat object at the start of a new paragraph of the page in front,
/// and let the page read it.
fn link_a_chat(v: &mut MainView, w: &mut Workspace, chat: ChatId, label: &str) {
    let root = v.document_root().expect("a page in front");
    let row =
        w.ws.insert(Parent::Node(root), Node::paragraph("").unwrap())
            .expect("row");
    w.ws.insert_pill(row, 0, &chat_object(chat.as_uuid(), label, "Chat"))
        .expect("pill");
    let TabView::Leaf(leaf) = v.active_view() else {
        panic!("a page in front");
    };
    leaf.set_viewport(900., 640.);
    View::adopt(leaf, &w.ws);
}

/// How the page in front draws its link to `chat`: the caption, and whether
/// it is dimmed.
fn drawn(v: &mut MainView, chat: ChatId) -> (String, bool) {
    let key = format!("chat:{}", chat.as_uuid());
    let TabView::Leaf(leaf) = v.active_view() else {
        panic!("a page in front");
    };
    Editing::body(leaf)
        .rows
        .iter()
        .flat_map(|row| row.pills.values())
        .find(|info| info.entity.as_deref() == Some(key.as_str()))
        .map(|info| (info.label.clone(), info.dangling))
        .expect("the page draws the link")
}

fn a_listed_chat(id: ChatId, title: &str, private: bool) -> koru_chats_ui::Chat {
    koru_chats_ui::Chat {
        id,
        title: title.into(),
        private,
        current_model: koru_ai_core::ModelSelection {
            provider: koru_ai_core::AiProviderId::parse("openai").unwrap(),
            requested_model: "gpt-test".into(),
            default_reasoning: koru_ai_core::ReasoningChoice::Default,
        },
        branched_from: None,
        agent_working_folder: None,
        agent_mode: None,
        agent_fast: None,
        pinned_at: None,
        profile_id: None,
        bot: None,
        created_at: koru_ai_core::Timestamp::from_millis(1),
        updated_at: koru_ai_core::Timestamp::from_millis(2),
    }
}

fn list_chats(v: &mut MainView, chats: Vec<koru_chats_ui::Chat>) {
    v.explore
        .chats_mut()
        .take_listing(Ok(koru_chats_ui::Listing {
            chats,
            agents: Vec::new(),
        }));
}

/// The window's label read, over a link this test holds the other end of.
fn labels_link(
    v: &mut MainView,
) -> (
    std::sync::mpsc::Receiver<Command>,
    std::sync::mpsc::SyncSender<Answer>,
) {
    let (link, commands, answers) = BotsLink::test_pair();
    *v.bot_labels_mut() = crate::bots::labels::ChatLabels::with_link(link);
    (commands, answers)
}

/// The chats the window asked the label read about, in order.
fn asked(commands: &std::sync::mpsc::Receiver<Command>) -> Vec<ChatId> {
    commands
        .try_iter()
        .filter_map(|command| match command {
            Command::Label { chat } => Some(chat),
            _ => None,
        })
        .collect()
}

fn chat_tabs_on(v: &MainView, chat: ChatId) -> usize {
    v.panes
        .iter_groups()
        .flat_map(|(_, group)| group.iter_tabs())
        .filter(|tab| tab.view.chat_id() == Some(chat))
        .count()
}

fn said(v: &MainView) -> Option<String> {
    v.toast
        .as_ref()
        .map(|(toast, _)| toast.message().to_owned())
}

fn reason(key: Key) -> Option<String> {
    Some(t(crate::format::lang(), key).to_owned())
}

/// Click the object, or Alt+click it and choose the middle of the cross.
fn follow(v: &mut MainView, w: &Workspace, gesture: &str, chat: ChatId) -> bool {
    match gesture {
        "click" => v.open_object(ObjectRef::Chat(chat.as_uuid()), OpenWhere::SameTab),
        "alt+click" => {
            v.pointer = (400.0, 300.0);
            let TabView::Leaf(leaf) = v.active_view() else {
                panic!("a page in front");
            };
            leaf.view_mut().wants_place_chooser = Some(Reference::ChatObject(chat.as_uuid()));
            assert!(v.drain_place_chooser(), "the ask opened the chooser");
            v.choose_place(&w.ws, Place::Middle)
        }
        _ => unreachable!(),
    }
}

// ------------------------------------------------ a chat from a paragraph

/// **`/chat` opens a new chat tab in front and writes nothing**: the tab
/// remembers the paragraph, the page keeps the tab it had, and no link is
/// owed until a message has been accepted.
#[test]
fn a_chat_asked_for_from_a_paragraph_opens_in_front_and_writes_nothing() {
    koru_features::testing::with(Features::ALL_ON, || {
        let (mut v, _w) = on_a_stored_page();
        let tabs = v.tabs().len();
        let page = v.tabs().active_tab().id;
        let node = koru_core::NodeId::new();
        let TabView::Leaf(leaf) = v.active_view() else {
            panic!("a page in front");
        };
        leaf.view_mut().wants_chat = Some((node, "Pricing is too low".into()));

        assert!(v.maintain_object_links());

        assert_eq!(v.tabs().len(), tabs + 1, "a new tab");
        let TabView::AiChat(chat) = &v.tabs().active_tab().view else {
            panic!("the chat is in front");
        };
        assert!(chat.holds_origin(), "it remembers the paragraph");
        assert!(v.tabs().iter().any(|tab| tab.id == page), "the page stays");
        assert!(v.pending_chat_origin_pills.is_empty(), "nothing is owed");
        assert_eq!(v.history.len(), 1, "Back returns to the page");

        // Asked once: the next pass starts nothing more.
        assert!(!v.maintain_object_links());
        assert_eq!(v.tabs().len(), tabs + 1);
    });
}

/// With Koru AI off nothing opens, and the ask is not left standing for the
/// moment it is switched on.
#[test]
fn with_koru_ai_off_a_chat_is_not_started() {
    koru_features::testing::with(AI_OFF, || {
        let (mut v, _w) = on_a_stored_page();
        let tabs = v.tabs().len();
        let TabView::Leaf(leaf) = v.active_view() else {
            panic!("a page in front");
        };
        leaf.view_mut().wants_chat = Some((koru_core::NodeId::new(), "Pricing".into()));

        assert!(!v.maintain_object_links());

        assert_eq!(v.tabs().len(), tabs);
        let TabView::Leaf(leaf) = v.active_view() else {
            panic!("the page is still in front");
        };
        assert!(leaf.view_mut().wants_chat.is_none(), "drained");
    });
}

// ------------------------------------------------------- the `@` picker

/// **The picker is fed *New chat* and this window's chats**: a private chat
/// and a chat with no title are not offered, the chats stay out until
/// something is typed, and with Koru AI off neither section is fed.
#[test]
fn the_picker_is_fed_new_chat_and_the_windows_chats() {
    koru_features::testing::with(Features::ALL_ON, || {
        let (mut v, _w) = on_a_stored_page();
        let (open, secret, untitled) = (ChatId::new(), ChatId::new(), ChatId::new());
        list_chats(
            &mut v,
            vec![
                a_listed_chat(open, "Pricing review", false),
                a_listed_chat(secret, "Salary talk", true),
                a_listed_chat(untitled, "  ", false),
            ],
        );

        let (new_chat, chats) = v.chat_picker_sections();

        let new_chat = new_chat.expect("a chat can be started from this page");
        assert_eq!(new_chat.role, NEW_CHAT);
        assert!(new_chat.show_when_empty);
        assert_eq!(new_chat.choices.len(), 1);
        assert_eq!(
            new_chat.choices[0].title,
            t(crate::format::lang(), Key::ChatsNew)
        );
        let chats = chats.expect("the chats section");
        assert_eq!(chats.role, koru_core::attributes::ROLE_CHAT);
        assert!(!chats.show_when_empty, "out until typed text asks for one");
        let offered: Vec<(&str, &str)> = chats
            .choices
            .iter()
            .map(|choice| (choice.id.as_str(), choice.title.as_str()))
            .collect();
        assert_eq!(
            offered,
            [(open.as_uuid().to_string().as_str(), "Pricing review")]
        );
    });
    koru_features::testing::with(AI_OFF, || {
        let (mut v, _w) = on_a_stored_page();
        list_chats(&mut v, vec![a_listed_chat(ChatId::new(), "Pricing", false)]);
        assert_eq!(v.chat_picker_sections(), (None, None));
    });
}

/// A page the window cannot place — no document, as a draft has none — is
/// not offered *New chat*, since the link would have nowhere to be written;
/// its chats can still be linked.
#[test]
fn new_chat_is_not_offered_where_a_link_could_not_be_written() {
    koru_features::testing::with(Features::ALL_ON, || {
        let (mut v, _w) = on_document();
        v.tabs_mut().active_mut().document = None;
        let (new_chat, chats) = v.chat_picker_sections();
        assert_eq!(new_chat, None);
        assert!(chats.is_some());
    });
}

// ------------------------------------------------------ what a link says

/// **A link to a chat this window lists wears the chat's current title**,
/// and follows a rename; nothing is asked about a chat the list holds.
#[test]
fn a_link_to_a_listed_chat_wears_its_current_title() {
    koru_features::testing::with(Features::ALL_ON, || {
        let (mut v, mut w) = on_document();
        let (commands, _answers) = labels_link(&mut v);
        let chat = ChatId::new();
        link_a_chat(&mut v, &mut w, chat, "Is this priced right?");
        assert_eq!(drawn(&mut v, chat), ("Is this priced right?".into(), false));

        list_chats(&mut v, vec![a_listed_chat(chat, "Pricing review", false)]);
        v.maintain_object_links();
        assert!(v.object_links_want_chats(), "the page needs the list");
        assert!(v.push_object_pills());
        assert_eq!(drawn(&mut v, chat), ("Pricing review".into(), false));
        assert!(!v.push_object_pills(), "nothing moved, nothing repaints");

        list_chats(
            &mut v,
            vec![a_listed_chat(chat, "Pricing, round two", false)],
        );
        v.maintain_object_links();
        assert!(v.push_object_pills());
        assert_eq!(drawn(&mut v, chat), ("Pricing, round two".into(), false));
        assert!(asked(&commands).is_empty());
    });
}

/// **Absence from the list is not an answer.** Before the list has loaded
/// nothing is asked and the stored label is drawn. Once it has, a chat it
/// lacks is asked about once: found (another profile's) keeps the stored
/// label, drawn normally; *not found* dims it; a read that failed says
/// nothing, and none of them is asked about twice.
#[test]
fn a_link_to_a_chat_the_list_lacks_is_asked_about_once_and_dims_only_when_missing() {
    koru_features::testing::with(Features::ALL_ON, || {
        for (answer, dimmed) in [
            (Ok(None), false),
            (Err(Failure::Refused("not_found".into())), true),
            (Err(Failure::lost()), false),
        ] {
            let case = format!("{answer:?}");
            let (mut v, mut w) = on_document();
            let (commands, answers) = labels_link(&mut v);
            let chat = ChatId::new();
            link_a_chat(&mut v, &mut w, chat, "Is this priced right?");

            v.maintain_object_links();
            v.push_object_pills();
            assert!(
                asked(&commands).is_empty(),
                "{case}: the list has not loaded"
            );

            list_chats(&mut v, Vec::new());
            v.maintain_object_links();
            assert!(!v.push_object_pills(), "{case}: not heard yet");
            assert_eq!(asked(&commands), [chat], "{case}");
            assert_eq!(
                drawn(&mut v, chat),
                ("Is this priced right?".into(), false),
                "{case}: never drawn broken while the window asks"
            );

            answers
                .send(Answer::Labelled {
                    chat,
                    result: answer,
                })
                .unwrap();
            v.place_opening_tabs();
            v.maintain_object_links();
            assert_eq!(v.push_object_pills(), dimmed, "{case}");
            assert_eq!(
                drawn(&mut v, chat),
                ("Is this priced right?".into(), dimmed),
                "{case}"
            );
            v.maintain_object_links();
            v.push_object_pills();
            assert!(asked(&commands).is_empty(), "{case}: asked once");
        }
    });
}

/// With Koru AI off the window says nothing about a chat and asks nothing:
/// the link draws the label stored in the page.
#[test]
fn with_koru_ai_off_a_link_is_drawn_from_the_page_and_nothing_is_asked() {
    koru_features::testing::with(AI_OFF, || {
        let (mut v, mut w) = on_document();
        let (commands, _answers) = labels_link(&mut v);
        let chat = ChatId::new();
        link_a_chat(&mut v, &mut w, chat, "Is this priced right?");
        list_chats(&mut v, Vec::new());

        v.maintain_object_links();
        assert!(!v.object_links_want_chats());
        assert!(!v.push_object_pills());

        assert_eq!(drawn(&mut v, chat), ("Is this priced right?".into(), false));
        assert!(asked(&commands).is_empty());
    });
}

// ------------------------------------------------------------ opening one

/// **With Koru AI off a chat object says why it does not open** — by a click
/// and from the place chooser alike — and opens nothing, asks nothing.
#[test]
fn with_koru_ai_off_a_chat_object_says_why_and_opens_nothing() {
    for gesture in ["click", "alt+click"] {
        koru_features::testing::with(AI_OFF, || {
            let (mut v, w) = on_document();
            let (commands, _answers) = labels_link(&mut v);
            let tabs = v.tabs().len();
            let chat = ChatId::new();

            assert!(
                follow(&mut v, &w, gesture, chat),
                "{gesture}: something to show"
            );

            assert_eq!(said(&v), reason(Key::ObjectChatNeedsAi), "{gesture}");
            assert_eq!(v.tabs().len(), tabs, "{gesture}");
            assert_eq!(chat_tabs_on(&v, chat), 0, "{gesture}");
            assert!(asked(&commands).is_empty(), "{gesture}");
        });
    }
}

/// **A chat this device does not have says so and opens no tab.** Nothing
/// is shown while the window asks; the answer *not found* is the reason
/// line, and the link on the page dims with it.
#[test]
fn a_chat_this_device_does_not_have_says_so_and_opens_no_tab() {
    for gesture in ["click", "alt+click"] {
        koru_features::testing::with(Features::ALL_ON, || {
            let (mut v, w) = on_document();
            let (commands, answers) = labels_link(&mut v);
            let tabs = v.tabs().len();
            let chat = ChatId::new();

            // The chooser closing is itself something to repaint; the click
            // has nothing to show while the window asks.
            let shown = follow(&mut v, &w, gesture, chat);
            assert_eq!(shown, gesture == "alt+click", "{gesture}: held");
            assert_eq!(asked(&commands), [chat], "{gesture}");
            assert_eq!(v.tabs().len(), tabs, "{gesture}: nothing while it asks");
            assert_eq!(said(&v), None, "{gesture}");

            answers
                .send(Answer::Labelled {
                    chat,
                    result: Err(Failure::Refused("not_found".into())),
                })
                .unwrap();
            assert!(v.place_opening_tabs(), "{gesture}");

            assert_eq!(said(&v), reason(Key::ObjectChatElsewhere), "{gesture}");
            assert_eq!(v.tabs().len(), tabs, "{gesture}: no tab");
            assert_eq!(chat_tabs_on(&v, chat), 0, "{gesture}");
            // Answered once: a later pass opens and says nothing more.
            v.toast = None;
            v.place_opening_tabs();
            assert_eq!(said(&v), None, "{gesture}");
        });
    }
}

/// **A chat the list lacks and the device has opens once the read says so**
/// — another profile's, which the chat view hands to its own window — and a
/// read that did not answer opens it too, so the chat tab can say what it
/// says about a service that is not answering.
#[test]
fn a_held_chat_object_opens_when_the_chat_is_found_or_the_read_fails() {
    for answer in [Ok(None), Err(Failure::lost())] {
        koru_features::testing::with(Features::ALL_ON, || {
            let case = format!("{answer:?}");
            let (mut v, _w) = on_document();
            let (_commands, answers) = labels_link(&mut v);
            let tabs = v.tabs().len();
            let chat = ChatId::new();

            assert!(!v.open_object(ObjectRef::Chat(chat.as_uuid()), OpenWhere::BackgroundTab));
            answers
                .send(Answer::Labelled {
                    chat,
                    result: answer,
                })
                .unwrap();
            assert!(v.place_opening_tabs(), "{case}");

            assert_eq!(chat_tabs_on(&v, chat), 1, "{case}");
            assert_eq!(
                v.tabs().len(),
                tabs + 1,
                "{case}: by the door it was asked by"
            );
            assert_eq!(said(&v), None, "{case}");
        });
    }
}

/// **A chat this window lists, or one a tab already shows, opens at once**
/// and asks nothing; so does any chat when there is nothing to ask through.
#[test]
fn a_known_chat_object_opens_at_once() {
    koru_features::testing::with(Features::ALL_ON, || {
        // Listed.
        let (mut v, _w) = on_document();
        let (commands, _answers) = labels_link(&mut v);
        let chat = ChatId::new();
        list_chats(&mut v, vec![a_listed_chat(chat, "Pricing review", false)]);
        assert!(v.open_object(ObjectRef::Chat(chat.as_uuid()), OpenWhere::NewTab));
        assert_eq!(chat_tabs_on(&v, chat), 1);
        // Already in a tab: focused, not doubled.
        assert!(v.open_object(ObjectRef::Chat(chat.as_uuid()), OpenWhere::NewTab));
        assert_eq!(chat_tabs_on(&v, chat), 1);
        assert!(asked(&commands).is_empty());

        // No way to ask: it opens as a link does.
        let (mut v, _w) = on_document();
        let unknown = ChatId::new();
        assert!(v.open_object(ObjectRef::Chat(unknown.as_uuid()), OpenWhere::NewTab));
        assert_eq!(chat_tabs_on(&v, unknown), 1);
    });
}

// ------------------------------- a Bot, a project and a terminal session

use koru_ai_core::bots::BotId;
use koru_core::attributes::{bot_object, project_object, session_object};
use koru_session_protocol::{ProfileKind, ProjectId, ProjectSummary, SessionId, SessionSummary};

use crate::bots::roster::RosterBot;

const AGENTS_OFF: Features = Features {
    agents: false,
    ..Features::ALL_ON
};

const PROJECTS_OFF: Features = Features {
    code: false,
    ..Features::ALL_ON
};

/// Put any inline object at the start of a new paragraph of the page in
/// front, and let the page read it.
fn link_an_object(v: &mut MainView, w: &mut Workspace, object: &koru_core::node::Attr) {
    let root = v.document_root().expect("a page in front");
    let row =
        w.ws.insert(Parent::Node(root), Node::paragraph("").unwrap())
            .expect("row");
    w.ws.insert_pill(row, 0, object).expect("pill");
    let TabView::Leaf(leaf) = v.active_view() else {
        panic!("a page in front");
    };
    leaf.set_viewport(900., 640.);
    View::adopt(leaf, &w.ws);
}

/// How the page in front draws the object under `key`: its caption, and
/// whether it is dimmed.
fn drawn_under(v: &mut MainView, key: &str) -> (String, bool) {
    let TabView::Leaf(leaf) = v.active_view() else {
        panic!("a page in front");
    };
    Editing::body(leaf)
        .rows
        .iter()
        .flat_map(|row| row.pills.values())
        .find(|info| info.entity.as_deref() == Some(key))
        .map(|info| (info.label.clone(), info.dangling))
        .expect("the page draws the link")
}

/// One pass of what the window does about links: which ones the pages
/// carry, then what each is called now.
fn settle(v: &mut MainView) {
    v.maintain_object_links();
    v.open_held_bot_objects();
    v.push_object_pills();
}

fn a_project(name: &str, root: Option<&str>) -> ProjectSummary {
    ProjectSummary {
        id: ProjectId::mint(),
        name: name.into(),
        root_directory: root.map(str::to_owned),
        workspace_scope: None,
        created_at_ms: 1,
    }
}

/// A running session of the first built-in profile of `kind`.
fn a_session(name: &str, kind: ProfileKind) -> SessionSummary {
    use koru_session_protocol::*;
    let profile = koru_session_profiles::built_in_profiles()
        .iter()
        .find(|profile| profile.kind == kind)
        .map(|profile| profile.id.clone())
        .expect("one of each kind");
    SessionSummary {
        id: SessionId::mint(),
        parent_session_id: None,
        profile,
        display_name: name.to_owned(),
        working_directory: None,
        mode: SessionMode::RawPty,
        process: ProcessState::Running,
        controller: ControllerState::Detached,
        managed: None,
        active_turn_id: None,
        attention: AttentionState::default(),
        pending_attachment_count: 0,
        capabilities: CapabilitySet::default(),
        project_id: None,
        handover: Default::default(),
        model: None,
        origin: Default::default(),
        raw_working: false,
        created_at_ms: 1,
    }
}

fn a_run_on(session: SessionId) -> koru_runs_ui::RunRow {
    let run = koru_delegate_core::RunId::from_uuid(uuid::Uuid::new_v4());
    koru_runs_ui::RunRow {
        run,
        name: koru_delegate_core::RunName::of(run).to_string(),
        objective: "Write the quarterly summary".into(),
        status: "Working".into(),
        needs_attention: false,
        session: Some(session),
        created_at_ms: 10,
        motion: koru_runs_ui::Motion::Working,
        results: 0,
    }
}

/// A Bot of the workspace the page in front belongs to.
fn a_bot_here(v: &MainView, name: &str) -> RosterBot {
    let home = v.assignment_home().expect("the page has a home");
    RosterBot::from(crate::bots::tests::bot(
        BotId::mint(),
        koru_store_core::ids::WorkspaceId::from_uuid(home.as_uuid()),
        name,
        false,
    ))
}

/// The roster, loaded for the workspace of the page in front, listing `bots`.
fn list_bots(v: &mut MainView, bots: Vec<RosterBot>) {
    let home = v.assignment_home().expect("the page has a home");
    let roster = v.explore.bots_mut();
    roster.set_workspace(Some(koru_store_core::ids::WorkspaceId::from_uuid(
        home.as_uuid(),
    )));
    roster.listed_for_test(bots);
}

fn titles(section: &koru_editor::components::entity_picker::ExtraSection) -> Vec<&str> {
    section
        .choices
        .iter()
        .map(|choice| choice.title.as_str())
        .collect()
}

/// **The picker is fed projects, and the terminals a person can go to**:
/// alive, not a chat's own process, not a Run's. Both stay out until
/// something is typed. The launcher goes on listing a Run's terminal.
#[test]
fn the_picker_is_fed_projects_and_the_terminals_a_person_can_go_to() {
    koru_features::testing::with(Features::ALL_ON, || {
        let (mut v, _w) = on_a_stored_page();
        let build = a_project("build", None);
        let build_id = build.id;
        v.explore
            .set_agent_projects(vec![build, a_project("  ", None)]);
        let mut shell = a_session("deploy shell", ProfileKind::Shell);
        shell.project_id = Some(build_id);
        let agent = a_session("Claude", ProfileKind::Agent);
        let mut ended = a_session("old shell", ProfileKind::Shell);
        ended.process = koru_session_protocol::ProcessState::Exited { code: Some(0) };
        let mut of_a_chat = a_session("chat process", ProfileKind::Agent);
        of_a_chat.origin = koru_session_protocol::SessionOrigin::Chat {
            chat_id: koru_session_protocol::ChatOriginId::mint(),
        };
        let of_a_run = a_session("run terminal", ProfileKind::Agent);
        let run_session = of_a_run.id;
        let shell_id = shell.id;
        v.explore
            .set_agent_sessions(vec![shell, agent, ended, of_a_chat, of_a_run]);
        v.explore.set_agent_runs(vec![a_run_on(run_session)]);

        let (projects, terminals) = v.place_picker_sections();

        let projects = projects.expect("Koru Projects is on");
        assert_eq!(projects.role, koru_core::attributes::ROLE_PROJECT);
        assert!(!projects.show_when_empty, "out until typed text asks");
        assert_eq!(titles(&projects), ["build"]);
        assert_eq!(projects.choices[0].id, build_id.to_string());
        let terminals = terminals.expect("the terminals section");
        assert_eq!(terminals.role, koru_core::attributes::ROLE_SESSION);
        assert!(!terminals.show_when_empty);
        assert_eq!(titles(&terminals), ["deploy shell", "Claude"]);
        assert_eq!(terminals.choices[0].id, shell_id.to_string());
        assert_eq!(
            terminals.choices[0].note.as_deref(),
            Some("build"),
            "which project it runs in"
        );

        // The launcher is as it was: a Run's terminal is one it lists.
        let listed: Vec<&str> = v
            .running_sessions(None)
            .map(|session| session.display_name.as_str())
            .collect();
        assert_eq!(listed, ["deploy shell", "Claude", "run terminal"]);
    });
}

/// With Agents off a shell is still offered and an agent's terminal is not;
/// no project is offered with Agents or Koru Projects off.
#[test]
fn the_picker_follows_the_agents_and_projects_switches() {
    koru_features::testing::with(AGENTS_OFF, || {
        let (mut v, _w) = on_a_stored_page();
        v.explore.set_agent_projects(vec![a_project("build", None)]);
        v.explore.set_agent_sessions(vec![
            a_session("deploy shell", ProfileKind::Shell),
            a_session("Claude", ProfileKind::Agent),
        ]);
        let (projects, terminals) = v.place_picker_sections();
        assert_eq!(projects, None);
        assert_eq!(titles(&terminals.expect("terminals")), ["deploy shell"]);
    });
    koru_features::testing::with(PROJECTS_OFF, || {
        let (mut v, _w) = on_a_stored_page();
        v.explore.set_agent_projects(vec![a_project("build", None)]);
        assert_eq!(v.place_picker_sections().0, None);
    });
}

/// **A project link wears the project's name**, follows a rename, and is
/// dimmed only once the session host has sent a catalog without it.
#[test]
fn a_project_link_wears_its_name_and_dims_only_on_a_catalog_without_it() {
    koru_features::testing::with(Features::ALL_ON, || {
        let (mut v, mut w) = on_a_stored_page();
        let mut project = a_project("build", None);
        let id = project.id;
        let key = format!("project:{id}");
        link_an_object(
            &mut v,
            &mut w,
            &project_object(&id.to_string(), "Build tools", "Project"),
        );

        // Nothing heard from the session host: the label stored in the page.
        settle(&mut v);
        assert_eq!(drawn_under(&mut v, &key), ("Build tools".into(), false));

        v.explore.set_agent_projects(vec![project.clone()]);
        settle(&mut v);
        assert_eq!(drawn_under(&mut v, &key), ("build".into(), false));

        project.name = "build-next".into();
        v.explore.set_agent_projects(vec![project]);
        settle(&mut v);
        assert_eq!(drawn_under(&mut v, &key), ("build-next".into(), false));

        // A catalog that no longer has it: this device does not have it.
        v.explore.set_agent_projects(Vec::new());
        settle(&mut v);
        assert_eq!(drawn_under(&mut v, &key), ("build-next".into(), true));
    });
}

/// **A terminal link wears the session's name while it runs, and reads
/// *Session ended* once it is gone** — never before the session host has
/// said what sessions there are.
#[test]
fn a_terminal_link_wears_its_name_and_reads_session_ended_once_gone() {
    koru_features::testing::with(Features::ALL_ON, || {
        let (mut v, mut w) = on_a_stored_page();
        let mut session = a_session("deploy shell", ProfileKind::Shell);
        let id = session.id;
        let key = format!("session:{id}");
        link_an_object(
            &mut v,
            &mut w,
            &session_object(&id.to_string(), "Deploy", "Terminal"),
        );

        settle(&mut v);
        assert_eq!(drawn_under(&mut v, &key), ("Deploy".into(), false));

        v.explore.set_agent_sessions(vec![session.clone()]);
        settle(&mut v);
        assert_eq!(drawn_under(&mut v, &key), ("deploy shell".into(), false));

        session.process = koru_session_protocol::ProcessState::Exited { code: Some(0) };
        v.explore.set_agent_sessions(vec![session]);
        settle(&mut v);
        let ended = t(crate::format::lang(), Key::ObjectSessionEnded).to_owned();
        assert_eq!(drawn_under(&mut v, &key), (ended, true));
    });
}

/// After a restart the session host's catalog is an answer and the session
/// is not in it: *Session ended*.
#[test]
fn a_terminal_link_to_a_session_koru_no_longer_knows_reads_session_ended() {
    koru_features::testing::with(Features::ALL_ON, || {
        let (mut v, mut w) = on_a_stored_page();
        let id = SessionId::mint();
        let key = format!("session:{id}");
        link_an_object(
            &mut v,
            &mut w,
            &session_object(&id.to_string(), "Deploy", "Terminal"),
        );
        v.explore.set_agent_sessions(Vec::new());
        settle(&mut v);
        let ended = t(crate::format::lang(), Key::ObjectSessionEnded).to_owned();
        assert_eq!(drawn_under(&mut v, &key), (ended, true));
    });
}

/// **A Bot link wears the Bot's name**, and is dimmed — keeping the name it
/// was linked under — only by a roster that has loaded for the workspace
/// the page belongs to.
#[test]
fn a_bot_link_wears_its_bots_name_and_dims_only_for_a_roster_about_its_page() {
    koru_features::testing::with(Features::ALL_ON, || {
        let (mut v, mut w) = on_a_stored_page();
        let bot = a_bot_here(&v, "Scout");
        let key = bot.id.as_uuid().to_string();
        link_an_object(
            &mut v,
            &mut w,
            &bot_object(bot.id.as_uuid(), "Scout the first", "Bot"),
        );

        // A roster not read yet says nothing.
        settle(&mut v);
        assert_eq!(
            drawn_under(&mut v, &key),
            ("@Scout the first".into(), false)
        );

        list_bots(&mut v, vec![bot.clone()]);
        settle(&mut v);
        assert_eq!(drawn_under(&mut v, &key), ("@Scout".into(), false));

        // Archived or deleted: gone from the roster of its own workspace.
        list_bots(&mut v, Vec::new());
        settle(&mut v);
        assert_eq!(drawn_under(&mut v, &key), ("@Scout".into(), true));

        // Back again (unarchived): drawn as it was.
        list_bots(&mut v, vec![bot]);
        settle(&mut v);
        assert_eq!(drawn_under(&mut v, &key), ("@Scout".into(), false));
    });
}

/// A roster about another workspace does not list this page's Bots, and its
/// silence is not an answer about them.
#[test]
fn a_roster_about_another_workspace_does_not_dim_a_bot_link() {
    koru_features::testing::with(Features::ALL_ON, || {
        let (mut v, mut w) = on_a_stored_page();
        let bot = a_bot_here(&v, "Scout");
        let key = bot.id.as_uuid().to_string();
        link_an_object(
            &mut v,
            &mut w,
            &bot_object(bot.id.as_uuid(), "Scout", "Bot"),
        );
        let roster = v.explore.bots_mut();
        roster.set_workspace(Some(koru_store_core::ids::WorkspaceId::new()));
        roster.listed_for_test(Vec::new());

        settle(&mut v);

        assert_eq!(drawn_under(&mut v, &key), ("@Scout".into(), false));
    });
}

/// **The Bots roster is needed by a page that links a Bot, and by nothing
/// else here**: not by a page without one, and never with Agents off.
#[test]
fn a_page_that_links_a_bot_needs_the_roster() {
    koru_features::testing::with(Features::ALL_ON, || {
        let (mut v, mut w) = on_a_stored_page();
        v.maintain_object_links();
        assert!(!v.object_links_want_bots(), "no Bot is linked");

        link_an_object(
            &mut v,
            &mut w,
            &bot_object(uuid::Uuid::new_v4(), "Scout", "Bot"),
        );
        v.maintain_object_links();
        assert!(v.object_links_want_bots());
    });
    koru_features::testing::with(AGENTS_OFF, || {
        let (mut v, mut w) = on_a_stored_page();
        link_an_object(
            &mut v,
            &mut w,
            &bot_object(uuid::Uuid::new_v4(), "Scout", "Bot"),
        );
        v.maintain_object_links();
        assert!(!v.object_links_want_bots(), "nothing opens a Bot");
    });
}

fn bot_tabs(v: &MainView) -> usize {
    v.panes
        .iter_groups()
        .flat_map(|(_, group)| group.iter_tabs())
        .filter(|tab| matches!(tab.view, TabView::Bot(_)))
        .count()
}

/// **A Bot object opens its Bot's tab, once**, and says why when it cannot:
/// Agents off, or a roster that does not list the Bot.
#[test]
fn a_bot_object_opens_its_bot_or_says_why() {
    koru_features::testing::with(Features::ALL_ON, || {
        let (mut v, _w) = on_a_stored_page();
        let bot = a_bot_here(&v, "Scout");
        let id = bot.id.as_uuid();
        list_bots(&mut v, vec![bot]);

        assert!(v.open_object(ObjectRef::Bot(id), OpenWhere::SameTab));
        assert_eq!(bot_tabs(&v), 1);
        assert!(matches!(v.tabs().active_tab().view, TabView::Bot(_)));
        assert_eq!(said(&v), None);
        // Followed again: the same tab.
        assert!(v.open_object(ObjectRef::Bot(id), OpenWhere::NewTab));
        assert_eq!(bot_tabs(&v), 1);

        let stranger = uuid::Uuid::new_v4();
        assert!(v.open_object(ObjectRef::Bot(stranger), OpenWhere::SameTab));
        assert_eq!(said(&v), reason(Key::ObjectBotUnavailable));
        assert_eq!(bot_tabs(&v), 1);
    });
    koru_features::testing::with(AGENTS_OFF, || {
        let (mut v, _w) = on_a_stored_page();
        assert!(v.open_object(ObjectRef::Bot(uuid::Uuid::new_v4()), OpenWhere::SameTab));
        assert_eq!(said(&v), reason(Key::ObjectBotNeedsAgents));
        assert_eq!(bot_tabs(&v), 0);
    });
}

/// **A Bot clicked before the roster was read is held, and the roster is
/// asked for**; it opens when the roster lists it, and a roster that loads
/// without it says the Bot is not available.
#[test]
fn a_bot_clicked_before_the_roster_loaded_is_held_until_it_answers() {
    koru_features::testing::with(Features::ALL_ON, || {
        let (mut v, _w) = on_a_stored_page();
        let bot = a_bot_here(&v, "Scout");
        let id = bot.id.as_uuid();

        v.open_object(ObjectRef::Bot(id), OpenWhere::SameTab);
        assert_eq!((bot_tabs(&v), said(&v)), (0, None), "held, nothing said");
        assert!(v.object_links_want_bots(), "the roster is needed now");
        // Still unread: still held.
        assert!(!v.open_held_bot_objects());
        assert!(v.object_links_want_bots());

        list_bots(&mut v, vec![bot]);
        assert!(v.open_held_bot_objects());
        assert_eq!(bot_tabs(&v), 1);
        assert!(!v.object_links_want_bots(), "nothing is held any more");
    });
    koru_features::testing::with(Features::ALL_ON, || {
        let (mut v, _w) = on_a_stored_page();
        v.open_object(ObjectRef::Bot(uuid::Uuid::new_v4()), OpenWhere::SameTab);
        list_bots(&mut v, Vec::new());
        assert!(v.open_held_bot_objects());
        assert_eq!(said(&v), reason(Key::ObjectBotUnavailable));
        assert_eq!(bot_tabs(&v), 0);
    });
}

/// **A `koru://bot/…` link opens what a Bot object opens**, from the place
/// chooser's door as well, and says the same line when it cannot.
#[test]
fn a_bot_link_opens_what_a_bot_object_opens() {
    koru_features::testing::with(Features::ALL_ON, || {
        let (mut v, w) = on_a_stored_page();
        let bot = a_bot_here(&v, "Scout");
        let id = bot.id.as_uuid();
        list_bots(&mut v, vec![bot]);

        assert!(v.open_reference(&w.ws, Reference::Bot(id), OpenWhere::NewTab));
        assert_eq!(bot_tabs(&v), 1);

        assert!(v.open_reference(
            &w.ws,
            Reference::Bot(uuid::Uuid::new_v4()),
            OpenWhere::SameTab
        ));
        assert_eq!(said(&v), reason(Key::ObjectBotUnavailable));
    });
}

/// A project with one worktree at its root, which has a task waiting.
fn a_git_project_with_a_waiting_task(v: &mut MainView) -> ProjectId {
    use koru_session_protocol::{
        WorktreeHead, WorktreeKoruMeta, WorktreeListOutcome, WorktreeSummary, WorktreeTaskState,
    };
    let root = "D:/work/build";
    let project = a_project("build", Some(root));
    let id = project.id;
    v.explore.set_agent_projects(vec![project]);
    v.code.worktrees.insert(
        id,
        WorktreeListOutcome::Worktrees {
            worktrees: vec![WorktreeSummary {
                path: root.into(),
                name: "main".into(),
                home: true,
                locked: false,
                missing: false,
                head: WorktreeHead::Branch {
                    name: "main".into(),
                },
                koru: Some(WorktreeKoruMeta {
                    created_ms: None,
                    base_ref: None,
                    chat: None,
                    profile: None,
                    agent: None,
                    model: None,
                    mode: None,
                    task: WorktreeTaskState::Pending,
                }),
            }],
            branches: vec!["main".into()],
            default_base: Some("main".into()),
        },
    );
    id
}

/// **A project object shows the project's page and starts nothing.** A
/// press on the worktree's row starts the task it has waiting instead of
/// showing the page; a link in a page never does.
#[test]
fn a_project_object_shows_the_project_and_never_starts_its_waiting_task() {
    koru_features::testing::with(Features::ALL_ON, || {
        let (mut v, _w) = on_a_stored_page();
        v.install_test_session_backend();
        let id = a_git_project_with_a_waiting_task(&mut v);

        assert!(v.open_object(ObjectRef::Project(id.as_uuid()), OpenWhere::SameTab));

        assert!(
            matches!(v.tabs().active_tab().view, TabView::CodeWorktree(_)),
            "the project's main worktree, shown"
        );
        assert_eq!(said(&v), None);
        assert_eq!(
            v.explore.navigator_mode(),
            crate::panes::explore::NavigatorMode::Code,
            "the navigator is where the project is"
        );
        assert_eq!(v.code.opening_project, None, "nothing is left waiting");
    });
    // The row's own press, for contrast: the task is started, and the page
    // is not what opens.
    koru_features::testing::with(Features::ALL_ON, || {
        let (mut v, _w) = on_a_stored_page();
        v.install_test_session_backend();
        let id = a_git_project_with_a_waiting_task(&mut v);
        assert!(v.open_worktree_row(id, "D:/work/build".into()));
        assert!(!matches!(
            v.tabs().active_tab().view,
            TabView::CodeWorktree(_)
        ));
    });
}

/// A project object says why it cannot open: this device does not have the
/// project, Koru Projects is off, or the session host has not answered —
/// which is an outage and is said as one.
#[test]
fn a_project_object_that_cannot_open_says_why() {
    let stranger = ObjectRef::Project(ProjectId::mint().as_uuid());
    koru_features::testing::with(Features::ALL_ON, || {
        let (mut v, _w) = on_a_stored_page();
        let tabs = v.tabs().len();
        assert!(v.open_object(stranger, OpenWhere::SameTab));
        assert_eq!(
            said(&v),
            Some(
                koru_i18n::code::t(
                    crate::format::lang(),
                    koru_i18n::code::Key::SessionsUnavailable
                )
                .to_owned()
            ),
            "not heard yet is not *on another device*"
        );

        v.explore.set_agent_projects(vec![a_project("build", None)]);
        assert!(v.open_object(stranger, OpenWhere::SameTab));
        assert_eq!(said(&v), reason(Key::ObjectProjectElsewhere));
        assert_eq!(v.tabs().len(), tabs);
    });
    for off in [PROJECTS_OFF, AGENTS_OFF] {
        koru_features::testing::with(off, || {
            let (mut v, _w) = on_a_stored_page();
            let project = a_project("build", None);
            let id = project.id;
            v.explore.set_agent_projects(vec![project]);
            assert!(v.open_object(ObjectRef::Project(id.as_uuid()), OpenWhere::SameTab));
            assert_eq!(said(&v), reason(Key::ObjectProjectNeedsProjects));
        });
    }
}

/// **A terminal object goes to the session's tab**, one per window, and
/// says why when it cannot: the session ended, or it is an agent's and
/// Agents is off. A shell opens with Agents off.
#[test]
fn a_terminal_object_goes_to_its_tab_or_says_why() {
    koru_features::testing::with(Features::ALL_ON, || {
        let (mut v, _w) = on_a_stored_page();
        let shell = a_session("deploy shell", ProfileKind::Shell);
        let mut ended = a_session("old shell", ProfileKind::Shell);
        ended.process = koru_session_protocol::ProcessState::Exited { code: Some(0) };
        let (shell_id, ended_id) = (shell.id, ended.id);
        v.explore.set_agent_sessions(vec![shell, ended]);
        let tabs = v.tabs().len();

        assert!(v.open_object(ObjectRef::Session(shell_id.as_uuid()), OpenWhere::SameTab));
        assert!(matches!(
            &v.tabs().active_tab().view,
            TabView::Session(view) if view.session == Some(shell_id)
        ));
        assert_eq!((v.tabs().len(), said(&v)), (tabs + 1, None));
        // Followed again: the same tab.
        assert!(v.open_object(ObjectRef::Session(shell_id.as_uuid()), OpenWhere::NewTab));
        assert_eq!(v.tabs().len(), tabs + 1);

        for gone in [ended_id, SessionId::mint()] {
            v.toast = None;
            assert!(v.open_object(ObjectRef::Session(gone.as_uuid()), OpenWhere::SameTab));
            assert_eq!(said(&v), reason(Key::ObjectSessionGone));
            assert_eq!(v.tabs().len(), tabs + 1);
        }
    });
    koru_features::testing::with(AGENTS_OFF, || {
        let (mut v, _w) = on_a_stored_page();
        let shell = a_session("deploy shell", ProfileKind::Shell);
        let agent = a_session("Claude", ProfileKind::Agent);
        let (shell_id, agent_id) = (shell.id, agent.id);
        v.explore.set_agent_sessions(vec![shell, agent]);

        assert!(v.open_object(ObjectRef::Session(agent_id.as_uuid()), OpenWhere::SameTab));
        assert_eq!(said(&v), reason(Key::ObjectSessionNeedsAgents));

        v.toast = None;
        assert!(v.open_object(ObjectRef::Session(shell_id.as_uuid()), OpenWhere::SameTab));
        assert_eq!(said(&v), None, "a shell is not an agent");
        assert!(matches!(v.tabs().active_tab().view, TabView::Session(_)));
    });
}

/// Before the session host has said what sessions there are, a terminal
/// that cannot be found is an outage, not an ended session.
#[test]
fn a_terminal_object_before_the_session_host_answered_says_it_is_not_answering() {
    koru_features::testing::with(Features::ALL_ON, || {
        let (mut v, _w) = on_a_stored_page();
        assert!(v.open_object(
            ObjectRef::Session(SessionId::mint().as_uuid()),
            OpenWhere::SameTab
        ));
        assert_eq!(
            said(&v),
            Some(
                koru_i18n::code::t(
                    crate::format::lang(),
                    koru_i18n::code::Key::SessionsUnavailable
                )
                .to_owned()
            )
        );
    });
}

/// **A terminal a Run drives is watched from a link, never attached to** —
/// the navigator's rule for the same session. The picker does not offer
/// one, but a link written before the Run took the session still names it.
#[test]
fn a_terminal_object_for_a_runs_session_watches_it() {
    koru_features::testing::with(Features::ALL_ON, || {
        let (mut v, _w) = on_a_stored_page();
        let session = a_session("run terminal", ProfileKind::Agent);
        let id = session.id;
        v.explore.set_agent_sessions(vec![session]);
        v.explore.set_agent_runs(vec![a_run_on(id)]);

        assert!(v.open_object(ObjectRef::Session(id.as_uuid()), OpenWhere::SameTab));

        let TabView::Session(view) = &v.tabs().active_tab().view else {
            panic!("the session's tab is in front")
        };
        assert_eq!(view.session, Some(id));
        assert!(view.watches_run, "it watches, and takes no controller");
    });
}
