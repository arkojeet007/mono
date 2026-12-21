// SPDX-License-Identifier: MPL-2.0

//! The Launcher in the window: the New Tab, the panel over it, what each
//! choice opens and where, and what is told to Recent. The surface on its own
//! — its keys, its rows, its words — is pinned in `koru-search-ui`.

use koru_core::{DocumentId, ProfileId, WorkspaceEntry};
use koru_i18n::fill;
use koru_workspace::Workspace;
use koru_workspace_host::{NavigationTarget, Settings};
use winit::keyboard::{Key, ModifiersState, NamedKey};

use koru_agent_wire::{AckState, LauncherIntent};

use super::*;
use crate::mainview::ToastPayload;
use crate::mainview::harness::*;

pub(super) const NONE: ModifiersState = ModifiersState::empty();

/// A window on a workspace that has a name, as one that has finished opening
/// is: a container with none shows no tiles.
pub(super) fn placed() -> (MainView, Workspace) {
    let (mut v, w) = container();
    stand_on(&mut v, &w, ProfileId::new());
    (v, w)
}

fn stand_on(v: &mut MainView, w: &Workspace, profile: ProfileId) {
    let id = w.ws.id().expect("workspace id");
    let workspaces = vec![WorkspaceEntry::new(id, "Alpha", 1)];
    View::set_pane_context(v, Vec::new(), profile, workspaces, Some(id));
}

fn primary() -> ModifiersState {
    if cfg!(target_os = "macos") {
        ModifiersState::SUPER
    } else {
        ModifiersState::CONTROL
    }
}

pub(super) fn press(v: &mut MainView, w: &mut Workspace, key: &Key, mods: ModifiersState) -> bool {
    let text = match key {
        Key::Character(text) => Some(text.to_string()),
        _ => None,
    };
    View::key(v, &mut w.ws, key, text.as_deref(), mods)
}

fn write(v: &mut MainView, w: &mut Workspace, words: &str) {
    for letter in words.chars() {
        press(v, w, &ch(&letter.to_string()), NONE);
    }
}

/// The Launcher the keyboard is on.
pub(super) fn surface(v: &mut MainView) -> &mut crate::search::SearchSurface {
    if v.search.is_some() {
        return v.search.as_mut().expect("just checked");
    }
    match &mut v.tabs_mut().active_mut().view {
        TabView::NewTab(page) => page.surface_mut().expect("a page with a place"),
        _ => panic!("no Launcher is in front"),
    }
}

/// Click the row or tile called `name`, where it was drawn.
fn click(v: &mut MainView, w: &mut Workspace, name: &str, ctrl: bool) {
    fn find(nodes: &[koru_draw::el::SemNode], name: &str) -> Option<koru_draw::geometry::Rect> {
        use koru_draw::el::{Action, Name};
        nodes.iter().find_map(|node| {
            let called = match &node.name {
                Some(Name::Text(words)) => words.starts_with(name),
                Some(Name::Key(key)) => t(crate::format::lang(), *key) == name,
                None => false,
            };
            (called && node.actions.contains(&Action::Click))
                .then_some(node.bounds)
                .or_else(|| find(&node.children, name))
        })
    }
    let page = surface(v);
    page.set_viewport(900.0, 800.0);
    // Laid out by a press on nothing.
    View::mouse_down(page, &mut w.ws, -1.0, -1.0, false);
    let nodes = page.spoken().0;
    let at = find(&nodes, name).unwrap_or_else(|| panic!("no {name} among {nodes:#?}"));
    let (x, y) = at.centre();
    assert!(View::mouse_down(page, &mut w.ws, x, y, ctrl));
    v.service_launchers();
}

fn word(key: Word) -> &'static str {
    t(crate::format::lang(), key)
}

fn named(key: Word, words: &str) -> String {
    fill(word(key), &[words])
}

fn new_tabs(v: &MainView) -> usize {
    v.panes
        .iter_groups()
        .flat_map(|(_, group)| group.iter_tabs())
        .filter(|tab| matches!(tab.view, TabView::NewTab(_)))
        .count()
}

fn commands(v: &mut MainView) -> Vec<TaskCommand> {
    v.take_wants_task_commands()
}

fn requests(v: &mut MainView) -> Vec<PaneRequest> {
    std::iter::from_fn(|| View::take_pane_request(v)).collect()
}

// ------------------------------------------------------------------ the tab

/// Twenty presses make one empty page and not one document: a strip has one
/// New Tab, and nothing is written until something is chosen.
#[test]
fn ctrl_t_makes_no_document_however_often_it_is_pressed() {
    let (mut v, mut w) = placed();
    let before = w.ws.version();
    for _ in 1..=20 {
        assert!(press(&mut v, &mut w, &ch("t"), primary()));
        assert_eq!(new_tabs(&v), 1);
    }
    assert_eq!(w.ws.version(), before);
    assert!(v.tabs().iter().all(|tab| tab.draft.is_none()));
    assert!(requests(&mut v).is_empty());
}

/// **One New Tab in a strip.** Asking for another from elsewhere brings the
/// open one to the front, the same tab and not a fresh one in its place.
#[test]
fn a_second_new_tab_is_the_one_already_open() {
    let (mut v, mut w) = placed();
    v.open_new_tab();
    let first = v.tabs().active_tab().id;
    let tabs = v.tabs().len();
    assert!(tabs > 1, "another tab to go to");
    let other = (0..tabs)
        .find(|i| v.tabs().get(*i).is_some_and(|tab| tab.id != first))
        .expect("a tab that is not the New Tab");
    v.select(other);
    assert_ne!(v.tabs().active_tab().id, first);

    assert!(press(&mut v, &mut w, &ch("t"), primary()));
    assert_eq!(v.tabs().len(), tabs, "no tab was added");
    assert_eq!(v.tabs().active_tab().id, first, "the open one is in front");
    assert_eq!(new_tabs(&v), 1);
}

#[test]
fn what_is_started_takes_the_new_tabs_place() {
    let (mut v, mut w) = placed();
    v.open_new_tab();
    let tabs = v.tabs().len();
    click(&mut v, &mut w, word(Word::LauncherDocument), false);
    assert_eq!(new_tabs(&v), 0);
    assert_eq!(v.tabs().len(), tabs, "one tab became the other");
    assert!(v.tabs().active_tab().draft.is_some(), "a new document");

    v.open_new_tab();
    click(&mut v, &mut w, word(Word::LauncherChat), false);
    assert_eq!((new_tabs(&v), v.tabs().len()), (0, tabs + 1));
    assert!(matches!(v.tabs().active_tab().view, TabView::AiChat(_)));

    v.open_new_tab();
    click(&mut v, &mut w, word(Word::LauncherTask), false);
    assert_eq!((new_tabs(&v), v.tabs().len()), (0, tabs + 2));
    assert!(matches!(v.tabs().active_tab().view, TabView::Tasks(_)));
}

/// Something already open in a tab comes forward, and the New Tab it was
/// chosen on is gone: choosing costs no tab.
#[test]
fn going_to_an_open_tab_closes_the_new_tab() {
    let (mut v, mut w) = placed();
    assert!(v.open_settings_page(koru_settings_ui::PageId::Editor));
    let tabs = v.tabs().len();
    let settings = v.tabs().active_tab().id;
    v.open_new_tab();
    write(&mut v, &mut w, "appearance");
    assert!(press(&mut v, &mut w, &Key::Named(NamedKey::Enter), NONE));
    assert_eq!(v.tabs().active_tab().id, settings, "there is one Settings");
    assert_eq!((new_tabs(&v), v.tabs().len()), (0, tabs));
    let TabView::Settings(view) = &v.tabs().active_tab().view else {
        unreachable!()
    };
    assert_eq!(view.page(), koru_settings_ui::PageId::Appearance);
}

#[test]
fn a_new_tab_is_not_pinned_not_popped_out_and_not_kept_for_next_time() {
    use koru_app_shell::TabElement as _;
    let (mut v, w) = placed();
    v.open_new_tab();
    assert!(!v.tabs().active_tab().pinnable());
    assert!(!v.pop_out(v.tabs().active()));
    let mut settings = Settings::default();
    View::capture(&v, &mut settings);
    let mut back = MainView::new();
    View::restore(&mut back, &w, &settings);
    assert_eq!(new_tabs(&back), 0);
}

// ------------------------------------------------------------- beside, apart

#[test]
fn shift_enter_puts_what_is_chosen_beside_the_page() {
    let (mut v, mut w) = placed();
    v.open_new_tab();
    press(
        &mut v,
        &mut w,
        &Key::Named(NamedKey::Enter),
        ModifiersState::SHIFT,
    );
    let panes: Vec<_> = v
        .panes
        .iter_groups()
        .map(|(_, group)| group.active_tab().draft.is_some())
        .collect();
    assert_eq!(
        panes,
        [false, true],
        "the new document is in the pane added"
    );
    assert_eq!(new_tabs(&v), 1, "and the page it was asked for on stays");
}

/// A document is put beside even when it is already a tab here: the split is
/// what was asked for, not the tab.
#[test]
fn a_document_chosen_beside_waits_for_its_split() {
    let (mut v, _w) = placed();
    v.open_new_tab();
    let document = DocumentId::new();
    let choice = Choice::Ask(PaneRequest::Navigate {
        target: NavigationTarget::Document {
            document,
            node: None,
        },
        match_text: None,
        disposition: SearchTargetDisposition::CurrentWindow,
    });
    assert!(v.choose(choice, Disposition::Split));
    assert_eq!(
        v.pending_lands.back(),
        Some(&(document, koru_editor::OpenWhere::Split(SplitSide::Right)))
    );
    assert!(matches!(
        requests(&mut v).as_slice(),
        [PaneRequest::Navigate {
            disposition: SearchTargetDisposition::SourceWindow,
            ..
        }]
    ));
}

/// Ctrl+N asks for a window, and Ctrl+Enter asks for one that opens on what
/// was chosen. This window keeps its tabs either way.
#[test]
fn another_window_is_asked_for_and_this_one_is_left_alone() {
    let (mut v, mut w) = placed();
    let mut before = Settings::default();
    View::capture(&v, &mut before);
    assert!(press(&mut v, &mut w, &ch("n"), primary()));
    assert!(matches!(v.take_new_window(), Some(None)));
    assert!(v.take_new_window().is_none(), "asked once");

    assert!(v.open_search());
    press(&mut v, &mut w, &Key::Named(NamedKey::Enter), primary());
    let Some(Some(seat)) = v.take_new_window() else {
        panic!("no window was asked for");
    };
    let mut after = Settings::default();
    View::capture(&v, &mut after);
    assert_eq!(before.tabs, after.tabs);
    assert_eq!(before.pane_tree, after.pane_tree);

    // The window that was asked for: one tab, and on it what was chosen once
    // its workspace is open.
    let (mut other, w) = container();
    other.pane_context = None;
    other.seat(Some(seat));
    assert_eq!((new_tabs(&other), other.tabs().len()), (1, 1));
    assert!(
        !other.finish_waiting(Instant::now()),
        "it waits for a place"
    );
    stand_on(&mut other, &w, ProfileId::new());
    assert!(other.finish_waiting(Instant::now()));
    assert_eq!((new_tabs(&other), other.tabs().len()), (0, 1));
    assert!(other.tabs().active_tab().draft.is_some());
}

#[test]
fn a_choice_that_waits_too_long_is_dropped() {
    let (mut v, _w) = container();
    v.pane_context = None;
    v.seat(Some(Seat::on(Choice::Command(Command::Welcome))));
    assert!(v.launcher_deadline().is_some());
    assert!(!v.finish_waiting(Instant::now() + ARRIVE_WITHIN));
    assert!(v.launcher_deadline().is_none());
    assert_eq!(new_tabs(&v), 1, "the window stays on its New Tab");
}

// ------------------------------------------------- started outside Koru

/// A window on a workspace, with an Agent listening to what it answers.
fn answering() -> (
    MainView,
    std::sync::mpsc::Receiver<koru_agent_wire::FromShell>,
    koru_agent_wire::Place,
) {
    let (mut v, _w) = placed();
    let (link, heard) = crate::agent::AgentLink::for_test();
    v.agent = link;
    let place = koru_agent_wire::Place {
        profile: v.launcher_profile().unwrap().to_storage(),
        workspace: v.current_workspace().unwrap().to_storage(),
    };
    (v, heard, place)
}

/// What this process does with `intent`: whether it asked for a window of its
/// own, and the seat in it.
fn arrives(v: &MainView, intent: koru_agent_wire::LauncherIntent) -> (bool, Seat) {
    let Some(crate::agent::FromTheAgent::Launch { id, intent }) =
        v.agent.intent_arrived("1".into(), intent)
    else {
        panic!("the first one opens");
    };
    let asked = arrived::ask(intent, v.agent.arrival(id));
    let Some(koru_workspace_host::AgentAsk::Launch {
        opens_on,
        own_window,
    }) = asked
    else {
        panic!("it is something a window opens on");
    };
    let seat: Box<Option<Seat>> = opens_on.downcast().unwrap();
    (own_window, seat.unwrap())
}

fn answers(heard: &std::sync::mpsc::Receiver<koru_agent_wire::FromShell>) -> Vec<AckState> {
    heard
        .try_iter()
        .filter_map(|message| match message {
            koru_agent_wire::FromShell::Request {
                body: koru_agent_wire::Request::AckLauncherIntent { state, .. },
                ..
            } => Some(state),
            _ => None,
        })
        .collect()
}

/// A question brought from outside is *received* once it is in a message box
/// on screen, and *done* only when its chat is closed (or, in the chat's own
/// tests, when the service takes it).
#[test]
fn a_chat_from_outside_answers_when_it_shows_the_words_and_when_it_closes() {
    for auto_send in [false, true] {
        let (mut v, heard, place) = answering();
        let (own_window, seat) = arrives(
            &v,
            LauncherIntent::NewChat {
                place,
                prompt: Some("what did the vet say?".into()),
                auto_send,
                attached: Default::default(),
            },
        );
        assert!(own_window);
        v.take_seat(seat);
        assert!(answers(&heard).is_empty(), "nothing shows it yet");
        assert!(v.finish_waiting(Instant::now()));
        assert_eq!(answers(&heard), [AckState::Received]);
        let chat = v.tabs_mut().active_mut().view.chat_view_mut().unwrap();
        assert_eq!(chat.composer_text(), "what did the vet say?");
        v.maintain_opened(Instant::now());
        assert!(answers(&heard).is_empty(), "it is not sent");
        let at = v.tabs().active();
        v.tabs_mut().close(at);
        assert_eq!(answers(&heard), [AckState::Done]);
    }
}

/// What carries no words is done as soon as it is open, and what belongs to
/// another workspace waits for it rather than opening in this one.
#[test]
fn what_is_started_outside_opens_in_its_own_workspace() {
    let (mut v, heard, place) = answering();
    let welcome = |place| LauncherIntent::OpenWelcome { place };
    let elsewhere = koru_agent_wire::Place {
        workspace: WorkspaceId::new().to_storage(),
        ..place.clone()
    };
    let (own_window, seat) = arrives(&v, welcome(elsewhere));
    assert!(!own_window, "Welcome is the main window's");
    let now = Instant::now();
    v.take_seat(seat);
    assert!(!v.finish_waiting(now));
    let Some(koru_workspace_host::AgentAsk::Launch { opens_on, .. }) =
        arrived::ask(welcome(place), v.agent.arrival("2".into()))
    else {
        panic!("it opens in this window");
    };
    let seat: Box<Option<Seat>> = opens_on.downcast().unwrap();
    v.take_seat(seat.unwrap());
    v.finish_waiting(now); // and the first does not hold it up
    assert!(matches!(v.tabs().active_tab().view, TabView::Welcome(_)));
    assert_eq!(answers(&heard), [AckState::Received, AckState::Done]);
    assert!(!v.finish_waiting(now + ARRIVE_WITHIN * 2));
    assert!(v.launcher_deadline().is_none());
    assert!(
        answers(&heard).is_empty(),
        "one that never opened says nothing"
    );
}

/// What is stored already is the shell's to show, in a window of its own; an
/// id that does not read opens nothing.
#[test]
fn a_stored_thing_from_outside_is_shown_by_the_shell() {
    let (v, heard, place) = answering();
    let document = |document: String| LauncherIntent::OpenDocument {
        place: place.clone(),
        document,
    };
    let id = DocumentId::new();
    let asked = arrived::ask(document(id.to_storage()), v.agent.arrival("1".into()));
    let Some(koru_workspace_host::AgentAsk::Open(request)) = asked else {
        panic!("the shell opens it");
    };
    assert!(matches!(
        *request,
        PaneRequest::Navigate {
            target: NavigationTarget::Document { document, node: None },
            disposition: SearchTargetDisposition::NewWindow,
            ..
        } if document == id
    ));
    assert_eq!(answers(&heard), [AckState::Done]);
    assert!(arrived::ask(document("no".into()), v.agent.arrival("2".into())).is_none());
    assert!(answers(&heard).is_empty());
}

// --------------------------------------------------------------- the words

/// Each row makes one thing with the words that were typed, from the page and
/// from the panel, and the words are not the next search.
#[test]
fn each_create_row_makes_one_thing_with_the_typed_words() {
    for panel in [false, true] {
        let open = |v: &mut MainView| match panel {
            true => v.open_search(),
            false => v.open_new_tab(),
        };
        let words = "zqx plan";
        // A task: saved to the Inbox, and the page stays where it is.
        let (mut v, mut w) = placed();
        open(&mut v);
        write(&mut v, &mut w, words);
        click(&mut v, &mut w, &named(Word::LchNewTaskNamed, words), false);
        assert!(
            matches!(
                commands(&mut v).as_slice(),
                [TaskCommand::Create { title, due: None, list: None, .. }] if title == words
            ),
            "panel: {panel}"
        );
        assert!(requests(&mut v).is_empty());
        assert!(v.search.is_none());
        assert_eq!(new_tabs(&v), usize::from(!panel));

        // Nothing is left to press Enter on twice, or to be searched again.
        open(&mut v);
        assert!(surface(&mut v).query_is_empty(), "panel: {panel}");

        let (mut v, mut w) = placed();
        open(&mut v);
        write(&mut v, &mut w, words);
        click(
            &mut v,
            &mut w,
            &named(Word::LchNewDocumentNamed, words),
            false,
        );
        assert_eq!(
            requests(&mut v),
            [PaneRequest::CreateDocument(words.to_owned())]
        );
        assert!(commands(&mut v).is_empty());

        let (mut v, mut w) = placed();
        open(&mut v);
        write(&mut v, &mut w, words);
        let chats = |v: &MainView| {
            v.tabs()
                .iter()
                .filter(|tab| matches!(tab.view, TabView::AiChat(_)))
                .count()
        };
        click(&mut v, &mut w, &named(Word::LchAskNamed, words), false);
        assert_eq!(chats(&v), 1);
        assert_eq!(new_tabs(&v), 0);
        assert!(requests(&mut v).is_empty() && commands(&mut v).is_empty());
    }
}

/// *Call the bank tomorrow* is a task called *Call the bank*, due tomorrow.
#[test]
fn a_task_keeps_its_day_and_loses_the_words_for_it() {
    let (mut v, mut w) = placed();
    v.open_new_tab();
    write(&mut v, &mut w, "Call zqx tomorrow");
    click(
        &mut v,
        &mut w,
        &named(Word::LchNewTaskNamed, "Call zqx"),
        false,
    );
    assert!(matches!(
        commands(&mut v).as_slice(),
        [TaskCommand::Create { title, due: Some(_), .. }] if title == "Call zqx"
    ));
}

/// The message a saved task leaves: where it went, *Open*, and *Undo*, which
/// takes the task back as it was saved.
#[test]
fn a_saved_task_can_be_opened_or_taken_back() {
    use koru_workspace::tasks::WriteReceipt;
    use koru_workspace_host::tasks::Landed;
    let (mut v, mut w) = placed();
    let root = a_document(&mut w.ws, "Tasks");
    let node =
        w.ws.insert(
            koru_core::schema::Parent::Node(root),
            koru_core::node::Node::paragraph("Buy milk").expect("a row"),
        )
        .expect("insert");
    let planted = koru_workspace::tasks::PlantedTask::read(&w.ws, node).expect("the task");
    let document = DocumentId::new();
    let landed = |planted, receipt| Landed {
        workspace: None,
        document,
        node: Some(node),
        caret: None,
        receipt,
        published: true,
        planted,
    };
    let receipt = Some(WriteReceipt {
        peer: 1,
        counter: 2,
    });
    let save = |v: &mut MainView| {
        let task = Create::Task {
            title: "Buy milk".into(),
            due: None,
        };
        assert!(v.choose(Choice::Create(task), Disposition::CurrentWindow));
        assert_eq!(commands(v).len(), 1);
        View::task_command_landed(v, &landed(Some(Box::new(planted.clone())), receipt));
    };

    let undo = |v: &mut MainView| {
        let Some((
            _,
            ToastPayload::TaskSaved {
                document,
                node,
                target,
                planted: Some(planted),
            },
        )) = v.toast.take()
        else {
            panic!("nothing to undo");
        };
        v.take_back_task(document, node, planted, target);
    };

    save(&mut v);
    let (toast, payload) = v.toast.as_ref().expect("it says so");
    assert_eq!(
        toast.message(),
        fill(
            word(Word::LchTaskSaved),
            &["Buy milk", word(Word::HomeInbox)]
        )
    );
    assert!(matches!(
        payload,
        ToastPayload::TaskSaved {
            planted: Some(_),
            ..
        }
    ));

    undo(&mut v);
    assert!(matches!(
        commands(&mut v).as_slice(),
        [TaskCommand::TakeBack { document: at, planted: back }]
            if *at == document && back.node() == node
    ));
    View::task_command_landed(&mut v, &landed(None, receipt));
    assert_eq!(
        v.toast.as_ref().expect("gone").0.message(),
        word(Word::LchTaskRemoved)
    );

    // Edited meanwhile: kept, and said so.
    save(&mut v);
    undo(&mut v);
    View::task_command_landed(&mut v, &landed(None, None));
    let (toast, payload) = v.toast.as_ref().expect("kept");
    assert_eq!(toast.message(), word(Word::LchTaskKept));
    assert!(matches!(
        payload,
        ToastPayload::TaskSaved { planted: None, .. }
    ));
}

// ------------------------------------------------------------ the terminals

fn running(profile: usize, folder: &str) -> koru_session_protocol::SessionSummary {
    use koru_session_protocol::*;
    let built_in = &built_in_profiles()[profile];
    SessionSummary {
        id: SessionId::mint(),
        parent_session_id: None,
        profile: built_in.id.clone(),
        display_name: "zqx terminal".to_owned(),
        working_directory: Some(folder.to_owned()),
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

fn first(kind: ProfileKind) -> usize {
    built_in_profiles()
        .iter()
        .position(|profile| profile.kind == kind)
        .expect("one of each kind")
}

/// A running terminal is found by its name, before anything else, and Enter
/// goes to the tab that has it.
#[test]
fn a_running_terminal_is_found_by_name_and_gone_to() {
    let (mut v, mut w) = placed();
    let session = running(first(ProfileKind::Shell), "/work");
    let id = session.id;
    v.explore.set_agent_sessions(vec![session]);
    assert!(v.open_session_tab_for_existing(id));
    let tab = v.tabs().active_tab().id;
    let tabs = v.tabs().len();
    v.open_new_tab();
    write(&mut v, &mut w, "zqx");
    press(&mut v, &mut w, &Key::Named(NamedKey::Enter), NONE);
    assert_eq!(v.tabs().active_tab().id, tab);
    assert_eq!((new_tabs(&v), v.tabs().len()), (0, tabs));
}

/// The tiles start the usual terminal; the commands offer every one there is.
#[test]
fn a_terminal_asked_for_by_name_offers_them_all() {
    for (command, wanted) in [
        (Command::NewShell, context_menu::shell_profile_items()),
        (
            Command::NewAgentTerminal,
            context_menu::agent_profile_items(),
        ),
    ] {
        let (mut v, _w) = placed();
        v.open_new_tab();
        assert!(v.choose(Choice::Command(command), Disposition::CurrentWindow));
        let menu = v.menu.as_ref().expect("a list to choose from");
        assert!(wanted.iter().all(|item| menu.items().contains(item)));
        assert_eq!(new_tabs(&v), 1, "nothing has opened yet");
    }
}

// ----------------------------------------------------------- telling Recent

#[test]
fn a_project_is_found_by_name_and_shown_in_its_view() {
    let (mut v, mut w) = placed();
    let project = koru_session_protocol::ProjectSummary {
        id: koru_session_protocol::ProjectId::mint(),
        name: "build".into(),
        root_directory: None,
        workspace_scope: None,
        created_at_ms: 1,
    };
    let row = koru_core::NodeId::from_uuid(project.id.as_uuid());
    v.explore.set_agent_projects(vec![project]);
    v.open_new_tab();
    v.feed_launchers();
    write(&mut v, &mut w, "build");
    press(&mut v, &mut w, &Key::Named(NamedKey::Enter), NONE);
    v.service_launchers();
    assert_eq!(
        v.explore.navigator_mode(),
        crate::panes::explore::NavigatorMode::Code
    );
    assert_eq!(v.explore.selection_nodes(), [row]);
    assert_eq!(v.explore.focused(), Some(row));
    assert!(v.sidebar.is_open());
}

/// **What to import is asked at the link that was pressed**, not in the
/// middle of the window.
#[test]
fn the_import_list_stands_at_its_link() {
    let (mut v, mut w) = placed();
    v.open_new_tab();
    v.feed_launchers();
    click(&mut v, &mut w, word(Word::LchImport), false);
    let link = v.command_on_page(Command::Import).expect("the link");
    let list = v.menu.as_ref().expect("the list").panel(v.viewport);
    assert_eq!(list.x, link.x);
    assert!(list.y >= link.y + link.h || list.y + list.h <= link.y);
}

fn recorded(v: &mut MainView) -> Vec<(koru_api_client::RecentKind, String)> {
    v.maintain_opened(Instant::now());
    std::mem::take(&mut v.opened.recorded)
        .into_iter()
        .map(|opened| (opened.kind, opened.target_id))
        .collect()
}

fn kinds(v: &mut MainView) -> Vec<koru_api_client::RecentKind> {
    recorded(v).into_iter().map(|(kind, _)| kind).collect()
}

#[test]
fn each_kind_is_recorded_once_when_it_is_opened_and_never_for_going_to_its_tab() {
    use koru_api_client::RecentKind as K;
    let (mut v, mut w) = placed();
    v.open_new_tab();
    assert!(kinds(&mut v).is_empty(), "a New Tab is nothing opened");

    let page = a_document(&mut w.ws, "Page");
    v.open_node(&w.ws, page);
    v.tabs_mut().active_mut().document = Some(DocumentId::from_uuid(page.as_uuid()));
    assert_eq!(
        recorded(&mut v),
        [(K::Document, page.as_uuid().to_string())]
    );

    let list = koru_core::ids::ListId::new();
    v.open_tasks_tab(RailTarget::List(list), false);
    assert_eq!(recorded(&mut v), [(K::TaskList, list.to_storage())]);

    let chat = koru_ai_ui::ChatId::new();
    v.open_ai_chat_tab_for(chat);
    assert_eq!(recorded(&mut v), [(K::Chat, chat.to_string())]);

    v.open_settings_page(koru_settings_ui::PageId::Editor);
    assert_eq!(recorded(&mut v), [(K::Settings, "editor".to_owned())]);

    let shell = running(first(ProfileKind::Shell), "/work");
    let agent = running(first(ProfileKind::Agent), "/work");
    let (shell_id, agent_id) = (shell.id, agent.id);
    v.explore.set_agent_sessions(vec![shell, agent]);
    v.open_session_tab_for_existing(shell_id);
    assert_eq!(kinds(&mut v), [K::Shell]);
    v.open_session_tab_for_existing(agent_id);
    assert_eq!(kinds(&mut v), [K::AgentTerminal]);

    let document = DocumentId::new();
    v.record_task(document, page);
    assert_eq!(
        recorded(&mut v),
        [(K::Task, document.as_uuid().to_string())]
    );

    // Every tab once more, by going to it.
    for index in 0..v.tabs().len() {
        v.select(index);
        assert!(kinds(&mut v).is_empty(), "tab {index}");
    }
}

#[test]
fn a_restored_window_records_nothing_until_something_is_opened() {
    let (mut v, mut w) = placed();
    let page = a_document(&mut w.ws, "Page");
    v.open_node(&w.ws, page);
    v.open_tasks_tab(RailTarget::List(koru_core::ids::ListId::new()), false);
    v.open_ai_chat_tab_for(koru_ai_ui::ChatId::new());
    let mut settings = Settings::default();
    View::capture(&v, &mut settings);

    let (mut back, _) = container();
    View::restore(&mut back, &w, &settings);
    stand_on(&mut back, &w, ProfileId::new());
    let came_back = |kind: fn(&TabView) -> bool| back.tabs().iter().any(|tab| kind(&tab.view));
    assert!(came_back(|view| matches!(view, TabView::Tasks(_))));
    assert!(came_back(|view| matches!(view, TabView::AiChat(_))));
    assert!(kinds(&mut back).is_empty());
    back.open_settings_page(koru_settings_ui::PageId::Editor);
    assert_eq!(kinds(&mut back), [koru_api_client::RecentKind::Settings]);
}

// ----------------------------------------------------------------- clearing

/// A clear takes this window's own list with it — the sidebar's Home and the
/// taskbar's — once, in every window on that profile and none on another.
#[test]
fn a_clear_empties_every_window_of_its_profile_once() {
    let (profile, other) = (ProfileId::new(), ProfileId::new());
    let window = |profile| {
        let (mut v, w) = container();
        stand_on(&mut v, &w, profile);
        v.recents = vec![DocumentId::new()];
        v.recents_stale = false;
        v
    };
    let mut here = window(profile);
    let mut beside = window(profile);
    let mut elsewhere = window(other);

    assert!(here.recents_were_cleared(profile, 41));
    for v in [&mut beside, &mut elsewhere] {
        v.maintain_opened(Instant::now());
    }
    for v in [&here, &beside] {
        assert!(v.recents.is_empty());
        assert!(v.recents_stale, "the taskbar's list follows");
        let mut settings = Settings::default();
        View::capture(v, &mut settings);
        assert_eq!(settings.recents_cleared_at_ms, 41);
    }
    assert_eq!(elsewhere.recents.len(), 1);

    // What is opened afterwards is kept: the same clear is not another one.
    here.recents = vec![DocumentId::new()];
    here.maintain_opened(Instant::now());
    assert_eq!(here.recents.len(), 1);
}

/// The Launcher outside Koru clears one profile's Recent, and the windows on
/// it are told by the Agent.
#[test]
fn a_clear_from_outside_empties_its_profile_and_no_other() {
    let (profile, other) = (ProfileId::new(), ProfileId::new());
    crate::mainview::opened::recents_cleared_elsewhere(profile, 43);
    for (on, left) in [(profile, 0), (other, 1)] {
        let (mut v, w) = container();
        stand_on(&mut v, &w, on);
        v.recents = vec![DocumentId::new()];
        v.maintain_opened(Instant::now());
        assert_eq!(v.recents.len(), left);
    }
}

/// A window that starts after a clear it has not heard of catches up, whether
/// the token is above or below the one it kept; one it has changes nothing.
#[test]
fn a_window_that_starts_later_compares_the_clear_it_kept() {
    for (kept, now, cleared) in [(7, 7, false), (7, 9, true), (9, 7, true), (0, 5, true)] {
        let profile = ProfileId::new();
        let (mut v, w) = container();
        let settings = Settings {
            recents_cleared_at_ms: kept,
            recents: vec![DocumentId::new()],
            ..Settings::default()
        };
        View::restore(&mut v, &w, &settings);
        stand_on(&mut v, &w, profile);
        // No answer about a clear is no clear.
        v.maintain_opened(Instant::now());
        assert_eq!(v.recents.len(), 1);
        v.recents_were_cleared(profile, now);
        assert_eq!(v.recents.is_empty(), cleared, "kept {kept}, heard {now}");
    }
}

// ------------------------------------------------------------ screen readers

/// The page is a region with its box, tiles and rows; the panel is a dialog,
/// and nothing behind it is offered. Pressing a tile by its name starts it.
#[test]
fn a_screen_reader_finds_the_page_and_the_panel_and_can_press_them() {
    use accesskit::{Action, Role};
    use koru_workspace_host::accessibility::{Scope, SemanticNode, ViewSlot};
    fn all<'a>(node: &'a SemanticNode, out: &mut Vec<&'a SemanticNode>) {
        out.push(node);
        for child in &node.children {
            all(child, out);
        }
    }
    let slot = ViewSlot::from_raw(1);
    for (panel, role) in [(false, Role::Region), (true, Role::Dialog)] {
        let (mut v, mut w) = placed();
        match panel {
            true => v.open_search(),
            false => v.open_new_tab(),
        };
        let page = surface(&mut v);
        page.set_viewport(900.0, 800.0);
        View::mouse_down(page, &mut w.ws, -1.0, -1.0, false);
        let tree = v.semantics(slot, Scope::Whole);
        let mut nodes = Vec::new();
        for node in &tree {
            all(node, &mut nodes);
        }
        let root = nodes
            .iter()
            .find(|node| {
                node.role == role
                    && node.children.iter().any(|child| {
                        let mut inside = Vec::new();
                        all(child, &mut inside);
                        inside.iter().any(|node| node.role == Role::SearchInput)
                    })
            })
            .unwrap_or_else(|| panic!("no {role:?} holds the search box"));
        assert!(!root.children.is_empty());
        let focus = v.accessibility_focus(slot).expect("somewhere");
        let mut inside = Vec::new();
        all(root, &mut inside);
        assert!(inside.iter().any(|node| node.occurrence == focus));
        let tile = inside
            .iter()
            .find(|node| {
                node.role == Role::Button
                    && node
                        .label
                        .as_deref()
                        .is_some_and(|label| label.starts_with(word(Word::LauncherDocument)))
            })
            .expect("the tile by its name")
            .occurrence;
        assert!(v.accessibility_action(&mut w.ws, tile, Action::Click, None));
        assert!(v.tabs().active_tab().draft.is_some());
        assert!(v.search.is_none());
        // Its ids go with it.
        assert!(!v.accessibility_action(&mut w.ws, tile, Action::Click, None));
    }
}
