// SPDX-License-Identifier: MPL-2.0

use koru_agent_wire::{FromAgent, Request};
use koru_window::WindowApp as _;

use super::*;
use crate::Paths;
use crate::app::shell_launch_arguments;
use crate::connection::Connection;
use crate::event::AgentEvent;

fn agent() -> Agent {
    Agent::new(
        Paths::for_root(std::path::PathBuf::from("C:/nowhere")),
        "device".into(),
        "instance".into(),
    )
}

fn home() -> Home {
    (ProfileId::new(), WorkspaceId::new())
}

/// A window on `at`, and what it is sent.
pub(super) fn window(agent: &mut Agent, id: u64, at: Home) -> std::sync::mpsc::Receiver<FromAgent> {
    let connection = ConnectionId(id);
    let (live, queue) = Connection::for_test(connection);
    agent.connections.push(live);
    agent.said(
        connection,
        1,
        Request::Hello {
            profile: at.0.to_storage(),
            workspace: at.1.to_storage(),
            profile_name: "Personal".into(),
            workspace_name: "Notes".into(),
            pinned: Vec::new(),
            reopen_claim: None,
        },
        std::time::Duration::ZERO,
    );
    queue
}

pub(super) fn pushed(queue: &std::sync::mpsc::Receiver<FromAgent>) -> Vec<Push> {
    std::iter::from_fn(|| queue.try_recv().ok())
        .filter_map(|frame| match frame {
            FromAgent::Push { body } => Some(body),
            _ => None,
        })
        .collect()
}

fn new(item: NewItem, words: Option<&str>) -> LauncherAction {
    LauncherAction::New {
        item,
        words: words.map(str::to_owned),
        disposition: Disposition::CurrentWindow,
    }
}

fn a_recent(kind: RecentKind, at: Option<Home>, target: &str) -> LauncherAction {
    LauncherAction::Recent {
        item: RecentItem {
            kind,
            profile_id: at.map_or_else(ProfileId::new, |(profile, _)| profile),
            workspace_id: at.map(|(_, workspace)| workspace),
            target_id: target.into(),
            sub_id: None,
            opened_at_ms: 1,
            title: None,
        },
        disposition: Disposition::NewWindow,
    }
}

/// What each thing becomes, and where it goes.
fn started(action: LauncherAction, home: Home, window: Option<Home>) -> (Home, LauncherIntent) {
    match chosen(action, Some(home), window) {
        Some(Chosen::Start(at, _, intent)) => {
            assert_eq!(intent.place().workspace, at.1.to_storage());
            (at, intent)
        }
        other => panic!("nothing was started: {other:?}"),
    }
}

#[test]
fn what_is_new_goes_to_the_chosen_workspace_and_opens_by_itself() {
    let (home, window) = (home(), home());
    for (action, kind) in [
        (new(NewItem::Document, None), "new_blank_document"),
        (new(NewItem::Chat, Some("hello")), "new_chat"),
        (new(NewItem::Shell, None), "open_session"),
        (new(NewItem::AgentTerminal, None), "open_session"),
        (
            LauncherAction::Command {
                command: Command::NewCanvas,
                disposition: Disposition::CurrentWindow,
            },
            "new_canvas",
        ),
    ] {
        let (at, intent) = started(action, home, Some(window));
        assert_eq!(at, home, "{kind}");
        assert_eq!(intent.as_str(), kind);
        assert!(intent.own_window(), "{kind}");
    }
}

/// Words on the Chat tile wait in its message box; *Ask* sends them.
#[test]
fn only_asking_sends_the_words() {
    let home = home();
    for (action, sent) in [
        (new(NewItem::Chat, Some("hello")), false),
        (
            LauncherAction::Create {
                create: Create::Ask {
                    text: "hello".into(),
                },
                disposition: Disposition::CurrentWindow,
            },
            true,
        ),
    ] {
        let (_, intent) = started(action, home, None);
        assert!(matches!(
            intent,
            LauncherIntent::NewChat { prompt: Some(words), auto_send, .. }
                if words == "hello" && auto_send == sent
        ));
    }
}

/// A page of the app is opened in the window that is there, and only without
/// one in the workspace new things go to.
#[test]
fn a_page_opens_in_the_window_there_is() {
    let (home, window) = (home(), home());
    let import = || LauncherAction::Command {
        command: Command::Import,
        disposition: Disposition::CurrentWindow,
    };
    assert_eq!(started(import(), home, Some(window)).0, window);
    assert_eq!(started(import(), home, None).0, home);
    let settings = || a_recent(RecentKind::Settings, None, "appearance");
    let (at, intent) = started(settings(), home, Some(window));
    assert_eq!(at, window);
    assert!(!intent.own_window());
}

#[test]
fn something_recent_opens_where_it_is() {
    let (home, elsewhere) = (home(), home());
    let id = uuid::Uuid::new_v4().to_string();
    let document = a_recent(RecentKind::Document, Some(elsewhere), &id);
    assert!(matches!(
        chosen(document, Some(home), None),
        Some(Chosen::Target(Target::Store { workspace, disposition: Disposition::NewWindow, .. }))
            if workspace == elsewhere.1
    ));
    let inbox = a_recent(RecentKind::TaskList, Some(elsewhere), "inbox");
    assert!(matches!(
        chosen(inbox, Some(home), None),
        Some(Chosen::Target(Target::List { list, .. })) if list == "inbox"
    ));
    let chat = a_recent(RecentKind::Chat, Some(elsewhere), &id);
    assert!(matches!(
        chosen(chat, Some(home), None),
        Some(Chosen::Chat { profile, .. }) if profile == elsewhere.0
    ));
    let bot = a_recent(RecentKind::Bot, Some(elsewhere), &id);
    let (at, intent) = started(bot, home, None);
    assert_eq!(at, elsewhere);
    assert!(matches!(
        intent,
        LauncherIntent::OpenBot {
            new_window: true,
            ..
        }
    ));
    let shell = a_recent(RecentKind::Shell, None, "powershell");
    assert!(matches!(
        started(shell, home, None),
        (at, LauncherIntent::OpenSession { profile_key: Some(key), .. })
            if at == home && key == "powershell"
    ));
    // An id nobody can read opens nothing.
    let broken = a_recent(RecentKind::Document, Some(elsewhere), "broken");
    assert_eq!(chosen(broken, Some(home), None), None);
}

/// **FIFO across the launch**: what was started while Koru opened arrives in
/// the window that says `Hello`, all of it and in order.
#[test]
fn everything_started_while_koru_opens_reaches_its_first_window() {
    let mut agent = agent();
    let at = home();
    for (id, action) in [
        ("shell", new(NewItem::Shell, None)),
        ("chat", new(NewItem::Chat, None)),
    ] {
        let (_, intent) = started(action, at, None);
        agent.router.start(
            &agent.registry,
            at.0,
            at.1,
            &Intent {
                id: id.into(),
                intent,
            },
            Instant::now(),
        );
    }
    let elsewhere = window(&mut agent, 70, home());
    let first = window(&mut agent, 71, at);
    let second = window(&mut agent, 72, at);
    let ids = |queue| -> Vec<String> {
        pushed(queue)
            .into_iter()
            .filter_map(|push| match push {
                Push::LauncherIntent { id, .. } => Some(id),
                _ => None,
            })
            .collect()
    };
    assert_eq!(ids(&first), ["shell", "chat"]);
    assert!(ids(&elsewhere).is_empty());
    assert!(ids(&second).is_empty());

    // A window that is there gets the next one at once.
    let (_, intent) = started(new(NewItem::Document, None), at, None);
    agent.start_intent(at, Uuid::new_v4(), intent);
    assert_eq!(ids(&first).len() + ids(&second).len(), 1);
}

/// Koru that is started for a window of its own keeps its main window hidden,
/// and its command line names the workspace and nothing anybody wrote.
#[test]
fn a_process_started_for_its_own_window_is_started_hidden() {
    let at = home();
    for (action, hidden) in [
        (new(NewItem::Chat, Some("a private question")), true),
        (new(NewItem::Shell, None), true),
        (new(NewItem::Bot, None), false),
    ] {
        let (_, intent) = started(action, at, None);
        let arguments = shell_launch_arguments(at.0, at.1, None, None, intent.own_window());
        assert_eq!(
            arguments.iter().any(|argument| argument == "--background"),
            hidden,
            "{intent:?}"
        );
        assert!(!arguments.concat().contains("private"));
    }
}

/// A launch that fails leaves nothing waiting, and says so where it was asked.
#[test]
fn a_launch_that_fails_brings_the_launcher_back_with_a_warning() {
    let mut agent = agent();
    let at = home();
    let (_, intent) = started(new(NewItem::Shell, None), at, None);
    agent.start_intent(at, Uuid::new_v4(), intent);
    assert_eq!(agent.router.pending_count(), 0);
    assert!(agent.overlay.is_some());
}

#[test]
fn clearing_recent_is_told_to_every_window_with_the_profile_it_was_for() {
    let mut agent = agent();
    let (one, other) = (home(), home());
    let queues = [window(&mut agent, 80, one), window(&mut agent, 81, other)];
    for queue in &queues {
        pushed(queue);
    }
    agent.tell_windows_recent_was_cleared(one.0, 42);
    for queue in &queues {
        assert_eq!(
            pushed(queue),
            [Push::ClearRecents {
                profile_id: one.0.to_storage(),
                cleared_at_ms: 42,
            }]
        );
    }
}

#[test]
fn settings_pages_and_terminals_have_names_here() {
    let found = Names.settings("dark theme");
    let page = found.first().expect("Appearance is found by what is on it");
    let item = |kind, target: &str| match a_recent(kind, None, target) {
        LauncherAction::Recent { item, .. } => item,
        _ => unreachable!(),
    };
    assert_eq!(
        Names.recent_name(&item(RecentKind::Settings, &page.id)),
        Some(page.name.clone())
    );
    assert!(
        Names
            .recent_name(&item(RecentKind::Shell, "powershell"))
            .is_some()
    );
    assert_eq!(
        Names.recent_name(&item(RecentKind::Shell, "gone")),
        None,
        "a terminal that is no longer offered is left out of Recent"
    );
}

/// The tile names the list new tasks go to in that workspace, and the Inbox
/// while it is not known or no longer there.
#[test]
fn the_task_tile_names_the_workspaces_own_list() {
    let workspace = WorkspaceId::new();
    let mut stored = koru_settings::GlobalSettings::default();
    stored
        .default_task_lists
        .insert(workspace.to_storage(), "list-1".into());
    let mut facts = Facts {
        workspace: Some(workspace),
        lists: vec![("list-1".into(), "Week 49".into())],
        ..Facts::default()
    };
    assert_eq!(
        defaults(&facts, &stored, Some(workspace)).task_list,
        "Week 49"
    );
    let another = Some(WorkspaceId::new());
    assert_eq!(defaults(&facts, &stored, another).task_list, "Inbox");
    facts.lists.clear();
    assert_eq!(
        defaults(&facts, &stored, Some(workspace)).task_list,
        "Inbox"
    );
}

/// An Agent whose disk may be written.
fn agent_at(root: &std::path::Path) -> Agent {
    Agent::new(
        Paths::for_root(root.to_path_buf()),
        "device".into(),
        "instance".into(),
    )
}

fn on_the_disk(agent: &Agent) -> usize {
    Spool::beside(&agent.paths.store_dir()).open().len()
}

fn a_question() -> LauncherIntent {
    LauncherIntent::NewChat {
        place: koru_agent_wire::Place {
            profile: String::new(),
            workspace: String::new(),
        },
        prompt: Some("what is due".into()),
        auto_send: true,
        attached: Attached::default(),
    }
}

/// **The words are on the disk before anything else happens to them**, and go
/// when a window says they were sent.
#[test]
fn a_chats_words_are_kept_until_a_window_is_done_with_them() {
    let root = tempfile::tempdir().unwrap();
    let mut agent = agent_at(root.path());
    let at = home();
    let queue = window(&mut agent, 90, at);
    pushed(&queue);
    let chosen = Chosen::Start(at, Uuid::new_v4(), a_question());
    let chosen = agent.kept(chosen).expect("the disk took them");
    assert_eq!(on_the_disk(&agent), 1);
    agent.open_chosen(chosen);
    let [Push::LauncherIntent { id, .. }] = &pushed(&queue)[..] else {
        panic!("the window was not given the chat");
    };
    let mut answer = |state| {
        agent.said(
            ConnectionId(90),
            2,
            Request::AckLauncherIntent {
                id: id.clone(),
                state,
            },
            std::time::Duration::ZERO,
        );
        (
            agent.launching.prompts.not_sent().count(),
            on_the_disk(&agent),
        )
    };
    assert_eq!(answer(koru_agent_wire::AckState::Received), (0, 1));
    assert_eq!(answer(koru_agent_wire::AckState::Done), (0, 0));
}

#[test]
fn words_go_back_to_the_launcher_when_their_window_dies_or_never_comes() {
    let root = tempfile::tempdir().unwrap();
    let mut agent = agent_at(root.path());
    let at = home();
    let queue = window(&mut agent, 91, at);
    let chosen = Chosen::Start(at, Uuid::new_v4(), a_question());
    let chosen = agent.kept(chosen).unwrap();
    agent.open_chosen(chosen);
    let id = pushed(&queue)
        .into_iter()
        .find_map(|push| match push {
            Push::LauncherIntent { id, .. } => Some(id),
            _ => None,
        })
        .unwrap();
    agent.said(
        ConnectionId(91),
        2,
        Request::AckLauncherIntent {
            id,
            state: koru_agent_wire::AckState::Received,
        },
        std::time::Duration::ZERO,
    );
    agent.drop_connection(ConnectionId(91));
    assert_eq!(agent.launching.prompts.not_sent().count(), 1);

    // No window at all, and Koru does not start.
    let chosen = agent
        .kept(Chosen::Start(home(), Uuid::new_v4(), a_question()))
        .unwrap();
    agent.open_chosen(chosen);
    assert_eq!(agent.launching.prompts.not_sent().count(), 2);
}

/// The disk is full: the Launcher stays with the words in it and says why.
#[test]
fn words_the_disk_refuses_stay_in_the_launcher() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("local"), b"in the way").unwrap();
    let mut agent = agent_at(root.path());
    agent.open_overlay();
    let chosen = Chosen::Start(home(), Uuid::new_v4(), a_question());
    assert!(agent.kept(chosen).is_none());
    let overlay = agent.overlay.as_ref().expect("it is still open");
    assert!(overlay.host_warning().is_some());
}

/// The words of a chat that never opened are the Launcher's first row. Enter
/// sends the same record again, so a window that has it knows it; Delete takes
/// it off the disk.
#[test]
fn words_that_were_not_sent_are_sent_again_or_thrown_away() {
    use winit::keyboard::{Key, ModifiersState, NamedKey};
    let root = tempfile::tempdir().unwrap();
    let mut agent = agent_at(root.path());
    let at = home();
    let chosen = agent
        .kept(Chosen::Start(at, Uuid::new_v4(), a_question()))
        .unwrap();
    let Chosen::Start(_, first, _) = &chosen else {
        panic!("a chat is started");
    };
    let first = *first;
    // Koru does not start in a test.
    agent.open_chosen(chosen);
    agent.open_overlay();
    agent.feed_overlay();
    let press = |agent: &mut Agent, key| {
        let surface = agent.overlay.as_mut().expect("it is open");
        surface.key(&Key::Named(key), None, ModifiersState::empty());
        agent.take_chosen()
    };
    let again = press(&mut agent, NamedKey::Enter);
    assert!(
        matches!(
            &again,
            Some(Chosen::Start(home, id, LauncherIntent::NewChat { prompt: Some(words), auto_send: true, .. }))
                if *home == at && *id == first && words == "what is due"
        ),
        "{again:?}"
    );
    assert_eq!(agent.launching.prompts.not_sent().count(), 0, "on its way");
    assert_eq!(on_the_disk(&agent), 1);

    agent.open_chosen(again.unwrap());
    agent.feed_overlay();
    assert_eq!(agent.launching.prompts.not_sent().count(), 1);
    assert_eq!(press(&mut agent, NamedKey::Delete), None);
    assert_eq!(on_the_disk(&agent), 0);
    assert_eq!(press(&mut agent, NamedKey::Enter), None, "the row is gone");
}

/// **A pasted picture is on the disk with the question about it**, goes to the
/// window as a file, and is gone when the chat is done with it.
#[test]
fn a_picture_waits_on_the_disk_with_its_question() {
    let root = tempfile::tempdir().unwrap();
    let mut agent = agent_at(root.path());
    agent.open_overlay();
    let picture = Pasted::Picture(koru_search_ui::PngBitmap {
        width: 4,
        height: 3,
        bytes: b"a picture".to_vec(),
    });
    for (note, prompt) in [("what is this?", Some("what is this?")), ("", None)] {
        let chosen = agent.ask_about(home(), &picture, note);
        let Some(Chosen::Start(_, id, intent)) = &chosen else {
            panic!("a chat is started");
        };
        let LauncherIntent::NewChat {
            prompt: words,
            auto_send,
            attached,
            ..
        } = intent
        else {
            panic!("a chat is started");
        };
        assert_eq!(words.as_deref(), prompt);
        assert_eq!(
            *auto_send,
            prompt.is_some(),
            "nothing is asked without words"
        );
        let file = attached.picture.clone().expect("it goes along");
        assert_eq!(std::fs::read(&file).unwrap(), b"a picture");

        // No window ever comes: it is offered again, whole.
        let id = id.to_string();
        agent.launching.prompts.undelivered(&id);
        let again = agent.send_again(&id);
        assert_eq!(again, chosen);
        agent.launching.prompts.undelivered(&id);
        agent.feed_overlay();
        agent.launching.prompts.done(&id);
        assert!(!file.exists());
    }
    assert_eq!(on_the_disk(&agent), 0);
}

#[test]
fn a_chat_without_words_is_listed_as_what_goes_with_it() {
    let root = tempfile::tempdir().unwrap();
    let mut agent = agent_at(root.path());
    agent.open_overlay();
    let files = Pasted::Files(vec!["plan.pdf".into()]);
    let text = Pasted::Text("# Plan\nFirst the site.".into());
    let mut seen = Vec::new();
    for (pasted, note, words) in [
        (&files, "", "plan.pdf"),
        (&files, "sign this?", "sign this?"),
        (&text, "", "Plan"),
        (&text, "short?", "short?"),
    ] {
        let asked = agent.ask_about(home(), pasted, note).expect("it is kept");
        let Chosen::Start(_, _, LauncherIntent::NewChat { attached, .. }) = &asked else {
            panic!("a chat");
        };
        let goes_along =
            matches!(pasted, Pasted::Text(text) if attached.text.as_ref() == Some(text));
        assert_eq!(goes_along, *pasted == text);
        let record = Spool::beside(&agent.paths.store_dir())
            .open()
            .into_iter()
            .find(|record| !seen.contains(&record.id))
            .expect("it is kept");
        let Captured::ChatPrompt(prompt) = &record.what else {
            panic!("a chat's words");
        };
        assert_eq!(words_of(prompt), words);
        seen.push(record.id);
    }
}

/// What a window was asked to open, by the token of the Settings page.
fn settings_pages(queue: &std::sync::mpsc::Receiver<FromAgent>) -> Vec<String> {
    pushed(queue)
        .into_iter()
        .filter_map(|push| match push {
            Push::LauncherIntent {
                intent: LauncherIntent::OpenSettings { page, .. },
                ..
            } => Some(page),
            _ => None,
        })
        .collect()
}

/// The tray's two Voice rows open Settings on its Voice page, in the window
/// last in use.
#[test]
fn voice_settings_open_in_the_window_last_in_use() {
    let mut agent = agent();
    let queue = window(&mut agent, 1, home());
    let _ = pushed(&queue);

    assert!(agent.offer_voice_settings());

    assert_eq!(settings_pages(&queue), ["voice"]);
    assert!(!agent.voice_settings_owed);
}

/// **A press with no window open is not lost.** The page is owed to the next
/// window and to that one only.
#[test]
fn voice_settings_with_no_window_wait_for_one() {
    let mut agent = agent();

    assert!(!agent.offer_voice_settings());
    assert!(agent.voice_settings_owed, "the ask was dropped");

    let first = window(&mut agent, 1, home());
    assert_eq!(settings_pages(&first), ["voice"]);
    let second = window(&mut agent, 2, home());
    assert_eq!(settings_pages(&second), Vec::<String>::new());
}

/// What a window was told about dictation into other apps.
fn dictation_chords(queue: &std::sync::mpsc::Receiver<FromAgent>) -> Vec<Option<String>> {
    pushed(queue)
        .into_iter()
        .filter_map(|push| match push {
            Push::GlobalDictation { shortcut, .. } => Some(shortcut),
            _ => None,
        })
        .collect()
}

/// **Settings draws the chord from what the Agent says**, so it is said to the
/// windows that are open when a registration ends, to one that opens later,
/// and again when a chord was refused: the window that asked is waiting.
#[test]
fn every_window_is_told_which_dictation_chord_the_system_gave() {
    let mut agent = agent();
    let early = window(&mut agent, 1, home());
    assert_eq!(dictation_chords(&early), [], "nothing is known yet");

    agent.wake(AgentEvent::HotkeyRegistered {
        action: crate::hotkey::Action::Dictation,
        shortcut: Some("Ctrl+Alt+D".into()),
    });
    assert_eq!(dictation_chords(&early), [Some("Ctrl+Alt+D".to_owned())]);

    let late = window(&mut agent, 2, home());
    assert_eq!(dictation_chords(&late), [Some("Ctrl+Alt+D".to_owned())]);

    // A chord wanted from Settings that another program holds.
    agent.hotkey_preparing = Some((7, "Ctrl+Shift+M".into()));
    agent.wake(AgentEvent::DictationHotkeyPrepared {
        generation: 7,
        requested: "Ctrl+Shift+M".into(),
        active: Some("Ctrl+Alt+D".into()),
        prepared: false,
    });
    assert_eq!(
        dictation_chords(&early),
        [Some("Ctrl+Alt+D".to_owned())],
        "refused, and said so with the chord still held"
    );
}
