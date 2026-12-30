// SPDX-License-Identifier: MPL-2.0

use std::sync::mpsc::{Receiver, SyncSender};

use super::*;
use crate::bots::link::Listing;
use crate::bots::tests::bot;
use koru_draw::el::{Name, SemNode};
mod thread_cases;

fn area() -> Rect {
    Rect::new(
        0.0,
        koru_draw::theme::CAPTION_H,
        koru_draw::theme::SIDEBAR_W,
        600.0,
    )
}

fn top() -> f32 {
    area().y + koru_draw::theme::CAPTION_H
}

struct Fixture {
    roster: BotsRoster,
    commands: Receiver<Command>,
    answers: SyncSender<Answer>,
    home: WorkspaceId,
}

/// A roster over a link the test answers, about one workspace, not shown.
fn fixture() -> Fixture {
    let (link, commands, answers) = BotsLink::test_pair();
    let mut roster = BotsRoster::with_link(link);
    let home = WorkspaceId::new();
    roster.set_workspace(Some(home));
    Fixture {
        roster,
        commands,
        answers,
        home,
    }
}

#[test]
fn shared_roster_shows_restart_dims_cached_rows_and_retires_denied_snapshots() {
    let Fixture {
        mut roster, home, ..
    } = fixture();
    let scope = Scope {
        owner: 1,
        profile: uuid::Uuid::new_v4(),
        workspace: home,
    };
    roster.set_scope(Some(scope));
    let snapshot = std::sync::Arc::new(crate::bots_hub::Snapshot {
        progress: None,
        archived_rooms: vec![],
        room_replies: vec![],
        rooms: vec![],
        features: Default::default(),
        bots: vec![bot(BotId::mint(), home, "fixture", true)],
        activity: koru_ai_core::bots::BotActivityPage {
            entries: vec![],
            rooms: vec![],
            truncated: false,
            next_cursor: None,
        },
        creations: Listing::all(Vec::new()),
        waiting: None,
    });
    roster.receive_snapshot(Update {
        problem: Some(Problem::Older),
        snapshot: Some(snapshot.clone()),
        ..Default::default()
    });
    assert_eq!(roster.notice(), Some(Words::BotsQueueRestart));
    assert!(!roster.writes_blocked());
    assert_eq!(roster.bots.len(), 1);
    roster.receive_snapshot(Update {
        problem: Some(Problem::Offline),
        snapshot: Some(snapshot.clone()),
        ..Default::default()
    });
    assert_eq!(roster.notice(), Some(Words::BotsQueueOffline));
    assert_eq!(roster.bots.len(), 1);
    assert!(roster.writes_blocked());
    assert!(!roster.ask_create());
    roster.receive_snapshot(Update {
        problem: Some(Problem::Denied),
        ..Default::default()
    });
    assert_eq!(roster.notice(), Some(Words::BotsNoAccess));
    assert!(roster.bots.is_empty() && roster.snapshot.is_none());
    roster.receive_snapshot(Update {
        problem: Some(Problem::from(Failure::Refused("schema_too_new".into()))),
        ..Default::default()
    });
    assert_eq!(roster.notice(), Some(Words::BotsUpdateRequired));
    assert!(roster.bots.is_empty() && roster.writes_blocked());
    roster.receive_snapshot(Update {
        snapshot: Some(snapshot),
        ..Default::default()
    });
    assert_eq!(roster.bots.len(), 1);
    roster.set_scope(Some(Scope { owner: 2, ..scope }));
    assert!(roster.bots.is_empty() && roster.snapshot.is_none());
}

impl Fixture {
    /// The one request the roster just sent: its sequence number.
    /// Its activity reads (S10) are skipped: see `activity_asked`.
    fn asked(&self) -> u64 {
        loop {
            match self.commands.try_recv().expect("a request was sent") {
                Command::List { seq, workspace } => {
                    assert_eq!(workspace, self.home, "about the window's workspace");
                    return seq;
                }
                // Its read of the team pause (M8) rides beside the list.
                Command::Activity { .. } | Command::TeamPause { .. } => continue,
                _ => panic!("a roster only lists"),
            }
        }
    }

    /// The activity read the roster just sent (S10): its sequence number.
    fn activity_asked(&self) -> u64 {
        loop {
            match self.commands.try_recv().expect("an activity read was sent") {
                Command::Activity { seq, workspace } => {
                    assert_eq!(workspace, self.home, "about the window's workspace");
                    return seq;
                }
                Command::List { .. } | Command::TeamPause { .. } => {
                    continue;
                }
                _ => panic!("a roster only lists and reads activity"),
            }
        }
    }

    /// Nothing is in the queue but the roster's own read of the team pause
    /// (M8), which rides beside each first pass after it is shown;
    /// `m8_ui_team_pause_a_hidden_roster_reads_nothing` holds that one.
    fn nothing_asked(&self) {
        while let Ok(command) = self.commands.try_recv() {
            assert!(
                matches!(command, Command::TeamPause { .. }),
                "no request was sent"
            );
        }
    }

    /// Answer a listing as the link's thread does: the Bots, then — the
    /// same request's second answer (S8) — its unfinished creations, none.
    fn answer(&mut self, seq: u64, result: Result<Vec<Bot>, Failure>) -> bool {
        let creations = match &result {
            Ok(_) => Ok(Listing::all(Vec::new())),
            Err(failure) => Err(failure.clone()),
        };
        self.answers
            .send(Answer::Listed {
                seq,
                workspace: self.home,
                result,
            })
            .expect("the roster's end is open");
        self.answers
            .send(Answer::Creations {
                seq,
                workspace: self.home,
                result: creations,
            })
            .expect("the roster's end is open");
        let changed = self.roster.maintain();
        let _ = frame_of(&self.roster);
        changed
    }

    /// Show the roster and answer its first request with `bots`.
    fn shown_with(&mut self, bots: Vec<Bot>) {
        self.roster.set_shown(true);
        assert!(self.roster.maintain());
        let seq = self.asked();
        assert!(self.answer(seq, Ok(bots)));
        assert_eq!(self.roster.load(), Load::Ready);
    }

    fn bot(&self, name: &str) -> Bot {
        bot(BotId::mint(), self.home, name, false)
    }

    fn ids(&self) -> Vec<BotId> {
        self.roster.bots().iter().map(|bot| bot.id).collect()
    }
}

/// The roster's frame, laid out as input and accessibility lay it out.
fn frame_of(roster: &BotsRoster) -> Frame {
    // Wherever a test looks at the roster, its published tree is one
    // AccessKit can take (`crate::bots::tests::assert_publishable`).
    crate::bots::tests::assert_publishable(
        "the roster",
        &crate::panes::explore::accessibility::roster_tree(roster),
    );
    crate::input_engine::with(|engine| roster.layout(engine, area(), top()).1)
}

fn names(nodes: &[SemNode]) -> Vec<String> {
    nodes
        .iter()
        .map(|node| match &node.name {
            Some(Name::Text(text)) => text.clone(),
            Some(Name::Key(key)) => t(Lang::En, *key).to_owned(),
            None => String::new(),
        })
        .collect()
}

/// **A roster that is needed while hidden lists its Bots and nothing more**
/// (ADR-000-objectlinks): a page links to a Bot and nobody opened the Bots
/// sidebar. It asks once, folds the answer, lays nothing out, and asks for
/// nothing again once it is no longer needed.
#[test]
fn a_roster_needed_while_hidden_lists_its_bots_and_lets_go_when_it_is_not() {
    let mut f = fixture();
    assert!(f.roster.set_needed(true));
    assert!(!f.roster.set_needed(true), "told twice is told once");
    assert!(f.roster.maintain());
    let seq = f.asked();
    assert_eq!(f.roster.load(), Load::Loading);
    assert!(f.roster.awaiting(), "an answer is owed");
    assert!(!f.roster.maintain(), "a pass with nothing back is nothing");
    f.nothing_asked();

    // Answered as the link's thread answers, with nothing drawing it.
    let scout = f.bot("Scout");
    f.answers
        .send(Answer::Listed {
            seq,
            workspace: f.home,
            result: Ok(vec![scout.clone()]),
        })
        .unwrap();
    f.answers
        .send(Answer::Creations {
            seq,
            workspace: f.home,
            result: Ok(Listing::all(Vec::new())),
        })
        .unwrap();
    assert!(f.roster.maintain());
    assert_eq!(f.roster.load(), Load::Ready);
    assert!(f.roster.row(scout.id).is_some(), "the Bot can be named");
    assert_eq!(f.roster.work().layouts, 0, "nothing drew it");
    assert!(!f.roster.awaiting(), "nothing is owed");

    assert!(f.roster.set_needed(false));
    for _ in 0..3 {
        assert!(!f.roster.maintain());
    }
    f.nothing_asked();
    assert!(!f.roster.awaiting());
}

/// **A hidden roster does no work**: no request while it is not shown, and
/// no layout — nothing drew it and nothing asked where its rows are. Shown,
/// it asks exactly once, and asking again needs a reason.
#[test]
fn a_hidden_roster_asks_nothing_and_lays_nothing_out() {
    let mut f = fixture();
    for _ in 0..3 {
        assert!(!f.roster.maintain());
    }
    f.nothing_asked();
    assert_eq!(f.roster.work(), Work::default(), "no request, no layout");
    assert!(!f.roster.awaiting(), "a hidden roster keeps no wake clock");

    f.roster.set_shown(true);
    assert!(f.roster.maintain());
    let seq = f.asked();
    assert_eq!(f.roster.work().commands, 1);
    assert_eq!(f.roster.work().layouts, 0, "asking lays nothing out");
    assert!(f.roster.awaiting());
    assert_eq!(f.roster.load(), Load::Loading);
    assert!(!f.roster.maintain(), "a pass with nothing back is nothing");
    f.nothing_asked();

    // Its answer, after it was hidden: folded only once it is shown again,
    // and being shown again asks once more, because a hidden roster cannot
    // know what changed.
    f.roster.set_shown(false);
    f.answers
        .send(Answer::Listed {
            seq,
            workspace: f.home,
            result: Ok(vec![f.bot("Scout")]),
        })
        .unwrap();
    assert!(!f.roster.maintain());
    assert!(f.roster.bots().is_empty(), "nothing folded while hidden");
    f.nothing_asked();
    f.roster.set_shown(true);
    assert!(f.roster.maintain());
    let again = f.asked();
    assert!(again > seq);
    assert!(!f.roster.maintain());
    f.nothing_asked();
    assert_eq!(f.roster.work().commands, 2);
    assert_eq!(f.roster.work().layouts, 0);
}

#[test]
fn newer_bot_work_asks_for_an_update_and_never_reports_an_empty_list() {
    let mut f = fixture();
    f.roster.set_shown(true);
    f.roster.maintain();
    let seq = f.asked();
    assert!(f.answer(seq, Err(Failure::Refused("schema_too_new".into()))));
    assert_eq!(f.roster.notice(), Some(Words::BotsUpdateRequired));
    assert!(!f.roster.list_retry_due_for_test());
}

/// **A listing Koru AI did not answer is asked again while the roster is
/// shown**, on the bounded clock — not only when it is hidden and shown
/// again (the first window run: after a restart the roster said *Koru AI
/// isn't answering…* for good). A lost connection is answered as the real
/// link answers it (`Failure::lost`, `link.rs`'s `Failure::of`); a refusal
/// that would only repeat starts no clock, and a hidden roster keeps none.
#[test]
fn an_unanswered_listing_is_asked_again_while_shown() {
    let mut f = fixture();
    f.roster.set_shown(true);
    f.roster.maintain();
    let seq = f.asked();
    assert!(f.answer(seq, Err(Failure::lost())));
    assert_eq!(f.roster.load(), Load::Unavailable);
    assert!(f.roster.awaiting(), "a clock runs while shown");
    assert!(f.roster.list_retry_due_for_test());
    assert!(f.roster.maintain());
    let again = f.asked();
    assert!(again > seq, "asked again without being shown again");
    assert!(f.answer(again, Ok(vec![f.bot("Scout")])));
    assert_eq!(f.roster.load(), Load::Ready);
    assert!(!f.roster.list_retry_due_for_test(), "answered: no clock");

    // A refusal the owner says is final: no clock.
    f.roster.owe_lifecycle_refresh();
    f.roster.maintain();
    let refused = f.asked();
    f.answer(refused, Err(Failure::Refused("wrong_owner".into())));
    assert!(!f.roster.list_retry_due_for_test(), "nothing to ask again");

    // Hidden, the clock stops; shown again, it asks once as it always did.
    f.roster.owe_lifecycle_refresh();
    f.roster.maintain();
    let lost = f.asked();
    f.answer(lost, Err(Failure::lost()));
    f.roster.set_shown(false);
    assert!(!f.roster.list_retry_due_for_test(), "no clock while hidden");
}

/// **A listing refused before the window is vouched for is asked again,
/// said as loading, and after a bounded while said as no access** — never
/// *Koru AI isn't answering…*, because Koru AI did answer (the second window
/// run, 2 of 2 restarts: `failure="forbidden"` 3 ms after the first frame,
/// and the roster said *isn't answering* until it was hidden and shown
/// again). The refusal is answered as the real link answers it: the AI
/// worker's `authorize` refusing a caller with no `bots.manage`, classified
/// by `link.rs`'s `Failure::of` (`Failure::unvouched_refusal`).
#[test]
fn a_listing_refused_before_the_window_is_vouched_for_is_asked_again() {
    let unvouched = Failure::unvouched_refusal;
    let published = |roster: &BotsRoster| {
        crate::panes::explore::accessibility::roster_tree(roster)
            .iter()
            .filter_map(|node| node.label.clone())
            .collect::<Vec<_>>()
    };
    let mut f = fixture();
    f.roster.set_shown(true);
    f.roster.maintain();
    let seq = f.asked();
    f.answer(seq, Err(unvouched()));
    assert_ne!(
        f.roster.notice(),
        Some(Words::BotsUnavailable),
        "Koru AI answered: it is not *isn't answering*"
    );
    assert_eq!(f.roster.notice(), Some(Words::BotsLoading));
    assert!(f.roster.awaiting(), "a clock runs while shown");
    assert!(f.roster.list_retry_due_for_test(), "asked again");
    assert!(f.roster.maintain());
    let again = f.asked();
    assert!(again > seq, "without being hidden and shown again");
    f.answer(again, Ok(vec![f.bot("Scout")]));
    assert_eq!(f.roster.load(), Load::Ready, "vouched for: listed");

    // Refused for longer than a starting Koru takes: no more asking, the
    // rows shown stay, and the sentence is about access.
    f.roster.owe_lifecycle_refresh();
    f.roster.maintain();
    let seq = f.asked();
    f.answer(seq, Err(unvouched()));
    assert_eq!(f.roster.load(), Load::Ready, "rows shown stay as they were");
    f.roster
        .vouching
        .age_for_test(crate::bots::link::UNVOUCHED_LIMIT);
    assert!(f.roster.list_retry_due_for_test());
    f.roster.maintain();
    let seq = f.asked();
    f.answer(seq, Err(unvouched()));
    assert_eq!(f.roster.load(), Load::Denied);
    assert_eq!(f.roster.notice(), Some(Words::BotsNoAccess));
    assert!(!f.roster.list_retry_due_for_test(), "no more asking");
    assert_eq!(f.roster.bots().len(), 1, "what was shown stays");
    assert!(
        published(&f.roster).contains(&t(Lang::En, Words::BotsNoAccess).to_owned()),
        "published as drawn: {:?}",
        published(&f.roster)
    );

    // Shown again, it has the whole while again.
    f.roster.set_shown(false);
    f.roster.set_shown(true);
    f.roster.maintain();
    let seq = f.asked();
    f.answer(seq, Err(unvouched()));
    assert_eq!(f.roster.notice(), Some(Words::BotsLoading));
    assert!(f.roster.list_retry_due_for_test());
}

/// **A Bot tab's own news reaches its row at once** — renamed, paused —
/// and a Bot the roster does not list is left to the list.
#[test]
fn a_tabs_news_changes_its_row_at_once() {
    let mut f = fixture();
    let scout = f.bot("Scout");
    f.shown_with(vec![scout.clone()]);
    let mut renamed = scout.clone();
    renamed.config.name = "Scout Renamed".into();
    renamed.paused = true;
    assert!(f.roster.know_bot(RosterBot::from(renamed)));
    assert_eq!(f.roster.bots()[0].name, "Scout Renamed");
    assert!(f.roster.bots()[0].paused);
    assert!(!f.roster.know_bot(RosterBot::from(f.bot("Other"))));
    assert_eq!(f.roster.bots().len(), 1);
}

/// **Only the latest request's answer is taken**: an older reply, or one
/// about another workspace, never replaces what the newer one says.
#[test]
fn a_stale_answer_is_ignored() {
    let mut f = fixture();
    f.roster.set_shown(true);
    f.roster.maintain();
    let first = f.asked();
    f.roster.set_shown(false);
    f.roster.set_shown(true);
    f.roster.maintain();
    let second = f.asked();
    assert_ne!(first, second);

    let fresh = f.bot("Fresh");
    assert!(!f.answer(first, Ok(vec![f.bot("Old")])), "the older reply");
    assert_eq!(f.roster.load(), Load::Loading);
    assert!(f.roster.bots().is_empty());
    f.answers
        .send(Answer::Listed {
            seq: second,
            workspace: WorkspaceId::new(),
            result: Ok(vec![f.bot("Elsewhere")]),
        })
        .unwrap();
    assert!(!f.roster.maintain(), "another workspace's reply");
    assert!(f.answer(second, Ok(vec![fresh.clone()])));
    assert_eq!(f.ids(), vec![fresh.id]);
    // A flat roster reads workspace activity, never per-Bot conversations.
    let mut activity = None;
    for command in f.commands.try_iter() {
        match command {
            Command::Activity { seq, workspace } => {
                assert_eq!(workspace, f.home);
                activity = Some(seq);
            }
            Command::TeamPause { .. } => {}
            _ => panic!("only workspace reads are owed"),
        }
    }
    f.answers
        .send(Answer::Activity {
            seq: activity.expect("the activity read"),
            workspace: f.home,
            result: Ok(activity_page(Vec::new(), false)),
        })
        .unwrap();
    f.roster.maintain();
    // And by its read of the team pause (M8), which rides beside them.
    f.answers
        .send(Answer::TeamPause {
            seq: 1,
            change: None,
            result: Err(Failure::Unanswered),
        })
        .unwrap();
    f.roster.maintain();
    assert!(
        f.roster.awaiting(),
        "an unanswered team read is asked again"
    );
    std::thread::sleep(std::time::Duration::from_millis(300));
    f.roster.maintain();
    f.answers
        .send(Answer::TeamPause {
            seq: 2,
            change: None,
            result: Ok(team_view(0, false, true)),
        })
        .unwrap();
    f.roster.maintain();
    assert!(!f.roster.awaiting());
}

/// **A failed read is never "no Bots"**: what was shown stays, under a line
/// saying the service is not answering — and a roster that never had an
/// answer says that, not the empty sentence.
#[test]
fn unavailable_keeps_the_last_snapshot_and_never_reads_as_empty() {
    let mut f = fixture();
    f.roster.set_shown(true);
    f.roster.maintain();
    let seq = f.asked();
    f.answer(seq, Err(Failure::lost()));
    assert_eq!(f.roster.load(), Load::Unavailable);
    let frame = frame_of(&f.roster);
    assert!(frame.contains(NOTICE), "it says why");
    assert!(!frame.contains(EMPTY), "a failure is not an empty roster");

    let (a, b) = (f.bot("Scout"), f.bot("Ledger"));
    f.roster.set_shown(false);
    f.roster.set_shown(true);
    f.roster.maintain();
    let seq = f.asked();
    f.answer(seq, Ok(vec![a.clone(), b.clone()]));
    f.roster.set_shown(false);
    f.roster.set_shown(true);
    f.roster.maintain();
    let seq = f.asked();
    f.answer(seq, Err(Failure::Refused("workspace_unavailable".into())));
    assert_eq!(f.roster.load(), Load::Unavailable);
    assert_eq!(f.ids(), vec![a.id, b.id], "what was shown stays");
    let frame = frame_of(&f.roster);
    assert!(frame.contains(NOTICE));
    assert!(frame.contains(row_key(a.id)) && frame.contains(row_key(b.id)));
    assert!(!frame.contains(EMPTY));
}

/// The empty roster is **one short line** (QUESTIONS O155): what a Bot is
/// The empty roster renders the unified borderless centered empty state
/// (`KoruSidebarEmptyState`) with the `+ Create bot` button (`CREATE`)
/// right below *Inbox* — clickable by pointer and reachable by keyboard.
#[test]
fn an_empty_roster_says_there_are_no_bots_yet() {
    let mut f = fixture();
    f.shown_with(Vec::new());
    let frame = frame_of(&f.roster);
    assert!(frame.contains(EMPTY));
    assert!(!frame.contains(NOTICE));
    assert!(
        frame.contains(CREATE),
        "unified empty state includes Create bot"
    );
    assert!(
        f.roster.keyboard_stops().contains(&CREATE),
        "and the keyboard can land on the Create bot button"
    );
    let btn = frame.node(CREATE).expect("Create bot button rect").rect;
    assert!(btn.w > 0.0 && btn.h > 0.0);
    let _ = f.commands.try_iter().count();
    f.roster
        .mouse_down(area(), top(), btn.centre().0, btn.centre().1);
    assert!(
        f.roster.take_wants_create(),
        "clicking Create bot opens the dialog"
    );
    assert!(!f.roster.take_wants_create(), "once");
    f.nothing_asked();
    let box_rect = frame.node(EMPTY).expect("empty state block is drawn").rect;
    assert!(box_rect.w > 0.0 && box_rect.h > 0.0);
    // The empty placeholder sits in the vertical middle of the remaining column
    // rather than pinned to the top under the filter chips.
    let mid_y = box_rect.y + box_rect.h * 0.5;
    assert!(
        mid_y > top() + (area().y + area().h - top()) * 0.35,
        "empty placeholder should sit near the vertical middle (box={box_rect:?}, area={:?})",
        area()
    );
    assert_eq!(t(Lang::En, Words::BotsNoneYet), "No bots yet");
}

/// **Selection is the Bot, not the row**: a refresh that reorders and adds
/// rows keeps the card and the keyboard on the same Bots; a Bot the answer
/// no longer lists lets go of the card.
#[test]
fn selection_and_focus_survive_a_reordering_refresh() {
    let mut f = fixture();
    let (a, b, c) = (f.bot("A"), f.bot("B"), f.bot("C"));
    f.shown_with(vec![a.clone(), b.clone()]);
    assert!(f.roster.ask_open(b.id));
    assert_eq!(f.roster.take_wants_open().map(|bot| bot.id), Some(b.id));
    assert!(f.roster.set_focus(a.id));

    f.roster.set_shown(false);
    f.roster.set_shown(true);
    // Hiding lets go of the keyboard; the card stays.
    assert!(!f.roster.has_keyboard());
    assert!(f.roster.set_focus(a.id));
    f.roster.maintain();
    let seq = f.asked();
    f.answer(seq, Ok(vec![c.clone(), b.clone(), a.clone()]));
    assert_eq!(f.ids(), vec![c.id, b.id, a.id]);
    assert_eq!(f.roster.selected(), Some(b.id));
    assert_eq!(f.roster.focus(), Some(row_key(a.id)));

    f.roster.set_shown(false);
    f.roster.set_shown(true);
    f.roster.set_focus(c.id);
    f.roster.maintain();
    let seq = f.asked();
    f.answer(seq, Ok(vec![a.clone()]));
    assert_eq!(f.roster.selected(), None, "B is gone");
    assert_eq!(
        f.roster.focus(),
        Some(row_key(a.id)),
        "the keyboard stays in the list"
    );
}

/// **One list, named, with one item per Bot in the roster's order**, each
/// named by the Bot and offering what the keyboard and pointer do; a paused
/// Bot says so in its name, and the card is the selected state.
#[test]
fn accessibility_names_the_list_and_each_bot_in_order() {
    let mut f = fixture();
    let a = f.bot("Scout");
    let b = bot(BotId::mint(), f.home, "Ledger", true);
    f.shown_with(vec![a.clone(), b.clone()]);
    f.roster.ask_open(a.id);
    let frame = frame_of(&f.roster);
    let roots = frame.semantics();
    assert_eq!(roots.len(), 1, "the list is the roster's one root");
    let list = &roots[0];
    assert_eq!(list.role, Role::List);
    assert_eq!(list.key, Some(LIST));
    assert_eq!(names(&roots), vec!["Bots"]);
    // Conversations remain inside their Bot tab.
    assert_eq!(names(&list.children), vec!["Scout", "Ledger, paused"]);
    let keys: Vec<_> = list.children.iter().map(|node| node.key).collect();
    assert_eq!(keys, vec![Some(row_key(a.id)), Some(row_key(b.id)),]);
    for item in &list.children {
        assert_eq!(item.role, Role::ListItem);
        assert!(item.focusable);
        assert!(item.actions.contains(&Action::Click));
    }
    for (index, bot) in [(0, a.id), (1, b.id)] {
        let item = &list.children[index];
        assert_eq!(item.actions, vec![Action::Click, Action::Focus]);
        assert!(
            item.children
                .iter()
                .any(|child| { child.key == Some(more_key(bot)) && child.role == Role::Button }),
            "each Bot exposes its own actions"
        );
    }
    assert_eq!(list.children[0].selected, Some(true));
    assert_eq!(list.children[1].selected, Some(false));
    assert!(frame.diagnostics.is_empty(), "{:?}", frame.diagnostics);
}

/// The words a row and the lines above it say, in every language — the
/// paused name keeps the Bot's own name, wherever the language puts it.
#[test]
fn every_word_the_roster_draws_is_in_all_eight_languages() {
    for lang in Lang::ALL {
        for key in [
            Words::BotsTitle,
            Words::BotsLoading,
            Words::BotsUnavailable,
            Words::BotsNoneYet,
            Words::BotsRunsOnThisComputer,
            Words::BotsPaused,
        ] {
            assert!(!t(lang, key).trim().is_empty(), "{lang:?} {key:?}");
        }
        let mut roster = BotsRoster::new();
        roster.set_lang(lang);
        let paused = RosterBot {
            name: "Scout".into(),
            paused: true,
            ..RosterBot::from(bot(BotId::mint(), WorkspaceId::new(), "fixture", true))
        };
        let name = roster.accessible_name(&paused);
        assert!(
            name.contains("Scout") && name != "Scout",
            "{lang:?}: {name}"
        );
    }
}

#[test]
fn the_keyboard_walks_only_bots_and_their_menus() {
    let mut f = fixture();
    let (a, b) = (f.bot("A"), f.bot("B"));
    f.shown_with(vec![a.clone(), b.clone()]);
    let expected = [row_key(a.id), more_key(a.id), row_key(b.id), more_key(b.id)];
    assert_eq!(f.roster.keyboard_stops(), expected);
    assert!(f.roster.focus_first());
    for key in expected {
        assert_eq!(f.roster.focus(), Some(key));
        assert!(frame_of(&f.roster).contains(key));
        f.roster.key(Press::Down);
    }
    assert!(f.roster.key(Press::Open));
    assert_eq!(f.roster.take_menu(), Some((Some(b.id), None)));
    assert!(f.roster.key(Press::Escape));
    assert!(!f.roster.has_keyboard());
}

#[test]
fn desktop_rows_show_the_same_two_aligned_actions_as_local_bots() {
    let mut f = fixture();
    let bot = f.bot("Desktop");
    let id = bot.id;
    f.shown_with(vec![bot]);
    f.roster.set_move_badges(vec![(
        id,
        koru_ai_ui::bot_move::Badge::Desktop,
        std::time::Instant::now(),
    )]);
    for unread in [false, true] {
        f.roster
            .set_unread(unread.then_some(id).into_iter().collect());
        f.roster.clear_hover();
        let idle = frame_of(&f.roster);
        assert!(!idle.nodes.iter().any(|n| n.name == "Bot desktop icon"));
        assert_eq!(
            idle.nodes
                .iter()
                .any(|n| n.name == "Bot unread conversations"),
            unread
        );
        let (x, y) = idle.node(row_key(id)).unwrap().rect.centre();
        f.roster.mouse_move(area(), top(), x, y);
        let frame = frame_of(&f.roster);
        assert!(
            !frame
                .nodes
                .iter()
                .any(|n| n.name == "Bot unread conversations")
        );
        let button = frame.node(more_key(id)).unwrap().rect;
        let toggle = frame
            .node(Key::model(id.as_uuid().as_u128(), "bot-expand-threads"))
            .unwrap()
            .rect;
        assert_eq!((button.w, button.h), (24., 24.));
        assert_eq!((toggle.w, toggle.h), (button.w, button.h));
        assert_eq!(button.centre().1, toggle.centre().1);
        assert_eq!(
            button.centre().1,
            frame.node(row_key(id)).unwrap().rect.centre().1
        );
        assert!(!frame.nodes.iter().any(|n| n.name == "Bot desktop icon"));
    }
}

#[test]
fn cloud_badges_still_explain_placement_on_the_avatar() {
    use koru_ai_ui::bot_move::Badge;
    let mut f = fixture();
    let bot = f.bot("Desktop");
    let id = bot.id;
    f.shown_with(vec![bot]);
    for (mode, label) in [
        (Badge::Ready, "Cloud · Light"),
        (Badge::Desktop, "Cloud · Desktop"),
    ] {
        f.roster
            .set_move_badges(vec![(id, mode, std::time::Instant::now())]);
        let frame = frame_of(&f.roster);
        let (x, y) = frame.node(face_key(id)).unwrap().rect.centre();
        assert_eq!(f.roster.rail_tooltip(area(), top(), x, y).unwrap().2, label);
    }
}

#[test]
fn a_press_on_a_row_asks_for_its_bot() {
    let mut f = fixture();
    let (a, b) = (f.bot("A"), f.bot("B"));
    f.shown_with(vec![a.clone(), b.clone()]);
    let frame = frame_of(&f.roster);
    let row = frame.node(row_key(b.id)).expect("B's row").rect;
    let (x, y) = row.centre();
    assert!(f.roster.mouse_move(area(), top(), x, y));
    assert!(f.roster.mouse_down(area(), top(), x, y));
    assert!(
        f.roster.take_wants_open().is_none(),
        "a press may become a drag"
    );
    assert!(f.roster.mouse_up());
    assert_eq!(f.roster.take_wants_open().map(|bot| bot.id), Some(b.id));
    assert_eq!(f.roster.selected(), Some(b.id));
    let below = area().y + area().h - 1.0;
    assert!(
        f.roster.mouse_down(area(), top(), x, below),
        "still the roster's"
    );
    assert_eq!(f.roster.take_wants_open().map(|bot| bot.id), None);
}

/// **A drag no longer reorders the list** (Steven, 2026-11-25: "Sort bots
/// by latest activity to the top"): the rows stay in order of activity, a
/// drag opens nothing, and Escape lets it go.
#[test]
fn dragging_within_the_list_leaves_its_order_and_opens_nothing() {
    let mut f = fixture();
    let (a, b, c) = (f.bot("A"), f.bot("B"), f.bot("C"));
    f.shown_with(vec![a.clone(), b.clone(), c.clone()]);
    let frame = frame_of(&f.roster);
    let (x, y) = frame.node(row_key(a.id)).unwrap().rect.centre();
    let (_, bottom) = frame.node(row_key(c.id)).unwrap().rect.centre();
    f.roster.mouse_down(area(), top(), x, y);
    f.roster.mouse_move(area(), top(), x, bottom);
    assert_eq!(f.ids(), vec![a.id, b.id, c.id]);
    assert!(f.roster.key(Press::Escape));
    assert_eq!(f.ids(), vec![a.id, b.id, c.id]);
    f.roster.mouse_down(area(), top(), x, y);
    f.roster.mouse_move(area(), top(), x, bottom);
    f.roster.mouse_up();
    assert!(f.roster.take_wants_open().is_none());
    assert_eq!(f.ids(), vec![a.id, b.id, c.id]);
}

#[test]
fn dragging_a_pin_reorders_without_opening_a_chat() {
    use super::pins::Pin;
    let mut f = fixture();
    let (a, b) = (f.bot("A"), f.bot("B"));
    let (first, second) = (Pin::Bot(a.id), Pin::Bot(b.id));
    f.shown_with(vec![a, b]);
    assert!(f.roster.change_pin(first, Words::ChatsPin));
    assert!(f.roster.change_pin(second, Words::ChatsPin));
    let frame = frame_of(&f.roster);
    let (x, y) = frame.node(second.key()).unwrap().rect.centre();
    let target = frame.node(first.key()).unwrap().rect;
    f.roster.mouse_down(area(), top(), x, y);
    f.roster.mouse_move(area(), top(), x, target.y + 3.);
    f.roster.mouse_up();
    assert_eq!(f.roster.visible_pins(), [second, first]);
    assert!(f.roster.take_wants_open().is_none());
}

/// **A right-click on a Bot's row raises its ⋯ menu where the pointer is**
/// (2026-11-24); beneath the rows it raises nothing and opens nothing.
#[test]
fn a_right_click_on_a_row_raises_its_menu_there() {
    let mut f = fixture();
    let (a, b) = (f.bot("A"), f.bot("B"));
    f.shown_with(vec![a.clone(), b.clone()]);
    let frame = frame_of(&f.roster);
    let (x, y) = frame.node(row_key(b.id)).expect("B's row").rect.centre();
    assert!(f.roster.context_menu(area(), top(), x, y));
    assert_eq!(f.roster.take_menu(), Some((Some(b.id), Some((x, y)))));
    assert!(f.roster.take_wants_open().is_none());
    let below = area().y + area().h - 1.0;
    assert!(!f.roster.context_menu(area(), top(), x, below));
    assert_eq!(f.roster.take_menu(), None);
}

/// **A Bot carried out of the column is on its way to a pane**: it is the
/// carried Bot, and the list stands as it was (2026-11-24).
#[test]
fn a_bot_carried_out_of_the_column_leaves_the_order_alone() {
    let mut f = fixture();
    let (a, b, c) = (f.bot("A"), f.bot("B"), f.bot("C"));
    f.shown_with(vec![a.clone(), b.clone(), c.clone()]);
    let frame = frame_of(&f.roster);
    let (x, y) = frame.node(row_key(a.id)).unwrap().rect.centre();
    let (_, bottom) = frame.node(row_key(c.id)).unwrap().rect.centre();
    f.roster.mouse_down(area(), top(), x, y);
    assert_eq!(f.roster.carried_bot(), None, "not yet a drag");
    f.roster.mouse_move(area(), top(), x, bottom);
    assert_eq!(f.ids(), vec![a.id, b.id, c.id], "a drag reorders nothing");
    let outside = area().x + area().w + 40.0;
    f.roster.mouse_move(area(), top(), outside, bottom);
    assert_eq!(f.ids(), vec![a.id, b.id, c.id], "as it was");
    assert_eq!(f.roster.carried_bot(), Some(a.id));
    assert!(f.roster.cancel_drag());
    assert_eq!(f.roster.carried_bot(), None);
}

#[test]
fn a_row_menu_does_not_open_the_bot_and_unread_is_independent_of_activity() {
    let mut f = fixture();
    let scout = f.bot("Scout");
    f.shown_with(vec![scout.clone()]);
    f.roster.press_key(more_key(scout.id));
    assert_eq!(f.roster.take_menu().unwrap().0, Some(scout.id));
    assert!(f.roster.take_wants_open().is_none());
    assert!(!f.roster.has_unread(scout.id));
    f.roster.set_unread([scout.id].into_iter().collect());
    assert!(f.roster.has_unread(scout.id));
    assert!(f.roster.activity().is_empty());
    assert!(
        f.roster
            .accessible_name(&RosterBot::from(scout))
            .contains(t(f.roster.lang, Words::ChatsStatusUnread))
    );
}

/// **Another workspace is another roster**: its rows and card go at once,
/// and the new one is asked about only when shown.
#[test]
fn a_workspace_change_clears_the_rows_and_asks_again_when_shown() {
    let mut f = fixture();
    let a = f.bot("A");
    f.shown_with(vec![a.clone()]);
    f.activity_asked();
    f.roster.ask_open(a.id);
    let other = WorkspaceId::new();
    f.roster.set_shown(false);
    assert!(f.roster.set_workspace(Some(other)));
    assert!(!f.roster.set_workspace(Some(other)), "no change, no work");
    assert!(f.roster.bots().is_empty());
    assert_eq!(f.roster.selected(), None);
    assert_eq!(f.roster.load(), Load::Cold);
    f.roster.maintain();
    f.nothing_asked();
    f.roster.set_shown(true);
    f.roster.maintain();
    match f.commands.try_recv().expect("asked once shown") {
        Command::List { workspace, .. } => assert_eq!(workspace, other),
        _ => panic!("a roster only lists"),
    }
}

/// With no link — which is every roster under test that was not given one
/// — nothing is asked and nothing claims to be loading.
#[test]
fn a_roster_with_no_link_asks_nothing() {
    let mut roster = BotsRoster::new();
    roster.start(None);
    roster.set_workspace(Some(WorkspaceId::new()));
    roster.set_shown(true);
    assert!(!roster.maintain());
    assert_eq!(roster.load(), Load::Cold);
    assert_eq!(roster.work().commands, 0);
}

// ------------------------------------------ running and Needs-you (S10)

fn activity_page(
    entries: Vec<(BotId, koru_ai_core::ChatId, BotActivityState)>,
    truncated: bool,
) -> BotActivityPage {
    BotActivityPage {
        rooms: vec![],
        next_cursor: None,
        entries: entries
            .into_iter()
            .map(|(bot_id, chat_id, state)| BotActivity {
                bot_id,
                chat_id,
                state,
            })
            .collect(),
        truncated,
    }
}

/// **The roster reads its activity after its own listing, once, and only
/// while shown** — coalesced: one read on its way at a time, and the one
/// owed meanwhile goes after it. A hidden roster asks nothing.
#[test]
fn activity_is_read_after_the_listing_once_and_coalesced() {
    let mut f = fixture();
    let scout = f.bot("Scout");
    f.shown_with(vec![scout.clone()]);
    let seq = f.activity_asked();
    f.nothing_asked();
    // Owed twice while one is on its way: one more, after it.
    f.roster.owe_activity();
    f.roster.owe_activity();
    assert!(f.roster.maintain());
    let listing = f.asked();
    assert!(
        !f.roster.maintain(),
        "one batched summary read for both changes"
    );
    f.nothing_asked();
    f.answer(listing, Ok(vec![scout]));
    assert!(f.roster.awaiting(), "an answer is owed");
    f.answers
        .send(Answer::Activity {
            seq,
            workspace: f.home,
            result: Ok(activity_page(Vec::new(), false)),
        })
        .unwrap();
    assert!(f.roster.maintain());
    f.activity_asked();
    f.nothing_asked();
    // Hidden: owed, but nothing goes.
    f.roster.set_shown(false);
    f.roster.owe_activity();
    assert!(!f.roster.maintain());
    f.nothing_asked();
}

/// **Each running or Needs-you conversation sits under its Bot**, wearing
/// the Chats list's mark and saying its state in words — the main one by
/// name — and a press opens that conversation. A Bot with none says
/// nothing: never *idle*. A read that stopped at its bound says more work
/// exists; a failed read keeps what was shown.
#[test]
fn running_and_needs_you_targets_remain_available_without_roster_subrows() {
    let mut f = fixture();
    let scout = f.bot("Scout");
    f.shown_with(vec![scout.clone()]);
    let seq = f.activity_asked();
    let other = koru_ai_core::ChatId::new();
    let targets = vec![
        (scout.id, scout.main_chat, BotActivityState::NeedsYou),
        (scout.id, other, BotActivityState::Running),
    ];
    f.answers
        .send(Answer::Activity {
            seq,
            workspace: f.home,
            result: Ok(activity_page(targets, false)),
        })
        .unwrap();
    f.roster.maintain();
    assert_eq!(f.roster.activity().len(), 2);
    let frame = frame_of(&f.roster);
    assert!(!frame.nodes.iter().any(|n| n.name == "Bot activity"));
    assert_eq!(
        f.roster.keyboard_stops(),
        vec![row_key(scout.id), more_key(scout.id)]
    );
}

/// Another workspace's activity is never this roster's.
#[test]
fn another_workspaces_activity_is_ignored() {
    let mut f = fixture();
    let scout = f.bot("Scout");
    f.shown_with(vec![scout.clone()]);
    let seq = f.activity_asked();
    assert!(!f.roster.take_activity(
        seq,
        WorkspaceId::new(),
        Ok(activity_page(
            vec![(scout.id, scout.main_chat, BotActivityState::Running)],
            false
        ))
    ));
    assert!(f.roster.activity().is_empty());
}

/// The Archived filter's request, skipping the roster's other reads.
fn archived_asked(f: &Fixture) -> u64 {
    loop {
        match f.commands.try_recv().expect("the Archived filter is asked") {
            Command::Lifecycle {
                seq,
                workspace,
                lifecycle,
            } => {
                assert_eq!(lifecycle, BotLifecycle::Archived);
                assert_eq!(workspace, f.home);
                return seq;
            }
            _ => continue,
        }
    }
}

#[test]
fn search_close_lives_inside_the_field_without_covering_text() {
    let _theme = crate::tests::lock_theme();
    let mut roster = BotsRoster::default();
    roster.inbox_fixture(WorkspaceId::new(), vec![], vec![], vec![], 0);
    for lang in koru_i18n::Lang::ALL {
        roster.lang = lang;
        assert!(roster.press_key(inbox::SEARCH));
        let (x, y) = roster.with_input_frame(area(), top(), |_, frame| {
            let outer = frame.rect_of("Search chats").unwrap();
            let field = frame.node(inbox::FIELD).unwrap().rect;
            let close = frame.node(inbox::SEARCH).unwrap().rect;
            assert!(close.x > outer.x && close.x + close.w < outer.x + outer.w);
            assert!(close.x + close.w <= field.x || field.x + field.w <= close.x);
            close.centre()
        });
        assert!(roster.mouse_down(area(), top(), x, y));
        assert!(roster.inbox.input.is_none());
    }
}

#[test]
fn hidden_status_menu_cannot_filter_the_roster_or_change_search() {
    let mut roster = BotsRoster::default();
    roster.inbox_fixture(WorkspaceId::new(), vec![], vec![], vec![], 0);
    assert!(roster.press_key(inbox::BOTS));
    roster.inbox.filters.search("Atlas");
    let original = roster.inbox.filters.clone();
    assert!(!roster.keyboard_stops().contains(&inbox::FILTER));
    assert!(!roster.press_key(inbox::FILTER));
    assert!(!roster.take_filter_menu());
    assert!(!roster.take_add_menu());
    assert_eq!(roster.inbox.filters, original);
    assert!(roster.set_unread_filter(true));
    assert!(roster.set_unread_filter(true));
    assert!(roster.only_unread());
    assert!(roster.set_unread_filter(false));
    assert_eq!(roster.inbox.filters, original);
}

/// **The Archived filter** (S14): closed, it asks nothing; opened, it asks
/// the owner's archived list once and lists each Bot, which opens its tab;
/// *Unarchive* is offered only where the window knows the Archive, and it
/// sends the Restore naming it at the listed revision. A hidden roster asks
/// nothing for it.
#[test]
fn the_archived_filter_lists_opens_and_unarchives() {
    let mut f = fixture();
    f.shown_with(Vec::new());
    f.roster.maintain();
    assert!(
        f.commands
            .try_iter()
            .all(|command| !matches!(command, Command::Lifecycle { .. })),
        "closed: nothing asked"
    );
    assert!(f.roster.press_archived(ARCHIVED_TOGGLE));
    assert_eq!(f.roster.archived_notice(), Some(Words::BotsArchivedLoading));
    f.roster.maintain();
    let seq = archived_asked(&f);
    let mut known = f.bot("Scout");
    known.lifecycle = BotLifecycle::Archived;
    known.revision = 4;
    // The owner names the Archive that holds it (`held_by`, filled in by
    // `with_lifecycle_holders` for `list_lifecycle`); this roster is fresh,
    // as after a restart, and remembers nothing of its own.
    let archive = BotRequestId::mint();
    known.held_by = Some(koru_ai_core::bots::BotLifecycleHolder {
        request_id: archive,
        kind: BotLifecycleKind::Archive,
        completed_at_ms: 7,
    });
    let mut older = f.bot("Older");
    older.lifecycle = BotLifecycle::Archived;
    f.answers
        .send(Answer::Lifecycle {
            seq,
            workspace: f.home,
            lifecycle: BotLifecycle::Archived,
            result: Ok(vec![known.clone(), older.clone()]),
        })
        .unwrap();
    assert!(f.roster.maintain());
    let frame = frame_of(&f.roster);
    assert!(frame.contains(archived_key(known.id)) && frame.contains(archived_key(older.id)));
    assert!(frame.contains(unarchive_key(known.id)));
    assert!(
        !frame.contains(unarchive_key(older.id)),
        "no Unarchive where the owner names no Archive"
    );
    assert_eq!(f.roster.archived_notice(), Some(Words::BotsUndoUnavailable));
    // A row opens its Bot's tab.
    assert!(f.roster.press_archived(archived_key(older.id)));
    assert_eq!(f.roster.take_wants_open().map(|row| row.id), Some(older.id));
    // Unarchive sends the Restore naming the Archive.
    assert!(f.roster.press_archived(unarchive_key(known.id)));
    let (request, command) = loop {
        match f.commands.try_recv().expect("a write") {
            Command::Write {
                request, command, ..
            } => break (request, *command),
            _ => continue,
        }
    };
    assert_eq!(
        command,
        BotCommand::Restore {
            request_id: request,
            bot_id: known.id,
            expected_revision: 4,
            source_request_id: archive
        }
    );
    assert!(f.roster.unarchiving(known.id));
    f.answers
        .send(Answer::Wrote {
            bot: known.id,
            request,
            result: Ok(BotResponse::Lifecycle {
                operation: koru_ai_core::bots::BotLifecycleProgress {
                    request_id: request,
                    bot_id: known.id,
                    kind: BotLifecycleKind::Restore,
                    chat_id: None,
                    source_request_id: Some(archive),
                    stage: BotLifecycleStage::Completed,
                    refusal: None,
                    members: Vec::new(),
                    left_in_place: Vec::new(),
                    routines_needing_access: Vec::new(),
                    routines_still_on: Vec::new(),
                },
            }),
        })
        .unwrap();
    f.roster.maintain();
    let _ = frame_of(&f.roster);
    let finished = f.roster.take_finished();
    assert_eq!(finished.len(), 1);
    assert_eq!(finished[0].reverses, Some(BotLifecycleKind::Archive));
    // Both lists are read again; hidden, nothing is.
    f.roster.set_shown(false);
    f.roster.maintain();
    let _ = f.commands.try_iter().count();
    f.roster.maintain();
    f.nothing_asked();
}

// ------------------------------------------------- unfinished creations (S8)

/// An unfinished creation of `home`, as the owner lists it.
fn unfinished(home: WorkspaceId, name: &str, retryable: bool) -> BotCreation {
    BotCreation {
        request_id: BotRequestId::mint(),
        bot_id: BotId::mint(),
        home_workspace: home,
        name: name.to_owned(),
        stage: BotCreationStage::Incomplete,
        phase: koru_ai_core::bots::BotCreationPhase::RolePending,
        reason: Some(if retryable {
            koru_ai_core::bots::BotCreationReason::StoreUnavailable
        } else {
            koru_ai_core::bots::BotCreationReason::RoleMissing
        }),
        retryable,
        role_page: None,
        role_page_unconfirmed: false,
        folder_binding: None,
        left_behind: None,
        bot: None,
    }
}

/// **A create tab's news reaches the Unfinished group at once** — shown or
/// not, before the roster lists again (the second window run: the group
/// appeared only once the roster was shown again). The creation is the
/// owner's own answer to the tab (`ReadBotCreation`/`CreateBotWithRole`,
/// stage `Incomplete`); one that ended leaves the group; another
/// workspace's is not this roster's.
#[test]
fn a_create_tabs_news_reaches_the_unfinished_group_at_once() {
    let mut f = fixture();
    f.shown_with(Vec::new());
    f.roster.set_shown(false);
    let stuck = unfinished(f.home, "Dark Check", true);
    assert!(f.roster.know_creation(stuck.clone()), "known at once");
    assert_eq!(f.roster.creations(), [stuck.clone()]);
    assert!(
        frame_of(&f.roster).contains(creation_retry_key(stuck.request_id)),
        "drawn with its Retry"
    );
    assert!(
        !f.roster.know_creation(stuck.clone()),
        "the same: nothing moved"
    );
    let mut done = stuck.clone();
    done.stage = BotCreationStage::Completed;
    assert!(f.roster.know_creation(done), "finished: out of the group");
    assert!(f.roster.creations().is_empty());
    let elsewhere = unfinished(WorkspaceId::new(), "Other", true);
    assert!(!f.roster.know_creation(elsewhere));
    assert!(f.roster.creations().is_empty());
}

/// **An unfinished row gives its state the row's whole width, under its
/// name and buttons, and nothing overlaps it** at the navigator's narrowest
/// width (the second window run, `scr-b12-04`: *The working folder
/// couldn't be made or read.* wrapped into a column about 90 px wide and
/// ran over *Show archived bots*). Laid out at the narrowest column and at
/// a wide one: the wrapped state is taller where it wraps — so its measured
/// height follows its lines — and the toggle starts below it.
#[test]
fn an_unfinished_rows_state_has_the_rows_width_and_overlaps_nothing() {
    // Measured in bundled Inter, as the explorer's popover baseline is: the
    // Windows default face (Segoe UI since main bfa6cf361) is narrower, and
    // the sentence would not wrap at the narrow width this test needs.
    let _theme = crate::tests::lock_theme();
    let was = koru_draw::theme::font_setting(koru_draw::theme::FontSlot::Ui);
    koru_draw::theme::set_ui_font(koru_draw::theme::FontChoice::Inter);
    struct Restore(Option<koru_settings::FontSetting>);
    impl Drop for Restore {
        fn drop(&mut self) {
            if let Some(was) = self.0.take() {
                koru_draw::theme::set_font_setting(koru_draw::theme::FontSlot::Ui, was);
            }
        }
    }
    let _restore = Restore(Some(was));
    let mut f = fixture();
    f.shown_with(Vec::new());
    let mut stuck = unfinished(f.home, "Dark Check", true);
    stuck.reason = Some(koru_ai_core::bots::BotCreationReason::FolderUnavailable);
    assert!(f.roster.know_creation(stuck.clone()));
    let narrow = Rect::new(0.0, area().y, koru_draw::theme::SIDEBAR_MIN_W, 600.0);
    let wide = Rect::new(0.0, area().y, 1200.0, 600.0);
    let rects = |within: Rect| {
        crate::input_engine::with(|engine| {
            let (_, frame) = f.roster.layout(engine, within, top());
            let rect = |key| frame.node(key).map(|node| node.rect).expect("drawn");
            (
                rect(creation_state_key(stuck.request_id)),
                rect(creation_retry_key(stuck.request_id)),
                rect(creation_abandon_key(stuck.request_id)),
                rect(UNFINISHED_HEADING),
            )
        })
    };
    let (state, retry, abandon, heading) = rects(narrow);
    assert!(
        state.w >= narrow.w * 0.75,
        "the state has the row's width: {state:?} in {narrow:?}"
    );
    assert!(
        state.y >= retry.y + retry.h - 0.5 && state.y >= abandon.y + abandon.h - 0.5,
        "under the name and its buttons: {state:?} {retry:?} {abandon:?}"
    );
    assert!(
        heading.y + heading.h <= retry.y + 0.5,
        "the group's heading stays above its row: {heading:?} {retry:?}"
    );
    let (wide_state, ..) = rects(wide);
    assert!(
        state.h > wide_state.h + 1.0,
        "wrapped, it is measured taller: {} at {} px, {} at {} px",
        state.h,
        narrow.w,
        wide_state.h,
        wide.w
    );
}

/// **A Retry or an Abandon from the group tells the window which creation
/// moved**, whatever it came to, so a create tab holding it reads it again
/// (the second window run: the tab went on offering Retry and Abandon).
#[test]
fn a_retry_from_the_group_says_which_creation_moved() {
    let mut f = fixture();
    f.shown_with(Vec::new());
    let stuck = unfinished(f.home, "Dark Check", true);
    f.roster.know_creation(stuck.clone());
    let _ = f.commands.try_iter().count();
    assert!(f.roster.retry(stuck.request_id));
    let _ = f.commands.try_iter().count();
    assert!(
        f.roster.take_creations_moved().is_empty(),
        "not before it answers"
    );
    let mut done = stuck.clone();
    done.stage = BotCreationStage::Completed;
    f.answers
        .send(Answer::Wrote {
            bot: stuck.bot_id,
            request: stuck.request_id,
            result: Ok(BotResponse::Creation { creation: done }),
        })
        .unwrap();
    f.roster.maintain();
    assert_eq!(f.roster.take_creations_moved(), [stuck.request_id]);
    assert!(f.roster.take_creations_moved().is_empty(), "taken once");
}

/// **A creation a restart interrupted is never invisible**: a roster made
/// fresh — as after a restart, knowing nothing of any draft — lists the
/// workspace's unfinished creations beside its Bots, from the listing's
/// second answer, in an *Unfinished* group with Retry where Retry can
/// finish it and Abandon, each by the creation's request alone.
#[test]
fn unfinished_creations_are_listed_after_a_restart_and_acted_on_by_id() {
    let mut f = fixture();
    f.roster.set_shown(true);
    assert!(f.roster.maintain());
    let seq = f.asked();
    f.answers
        .send(Answer::Listed {
            seq,
            workspace: f.home,
            result: Ok(Vec::new()),
        })
        .unwrap();
    assert!(f.roster.maintain());
    assert!(f.roster.awaiting(), "the creations are still owed");
    let (stuck, ended) = (
        unfinished(f.home, "Scout", true),
        unfinished(f.home, "CFO", false),
    );
    f.answers
        .send(Answer::Creations {
            seq,
            workspace: f.home,
            result: Ok(Listing::all(vec![stuck.clone(), ended.clone()])),
        })
        .unwrap();
    assert!(f.roster.maintain());
    assert_eq!(f.roster.creations().len(), 2);
    let frame = frame_of(&f.roster);
    assert!(frame.contains(UNFINISHED_HEADING));
    assert!(frame.contains(creation_retry_key(stuck.request_id)));
    assert!(frame.contains(creation_abandon_key(stuck.request_id)));
    assert!(
        !frame.contains(creation_retry_key(ended.request_id)),
        "no Retry where Retry cannot finish it"
    );
    assert!(frame.contains(creation_abandon_key(ended.request_id)));
    assert_eq!(
        f.roster.creation_accessible_name(&stuck),
        koru_i18n::fill(t(Lang::En, Words::BotsUnfinishedRow), &["Scout"])
    );
    assert_eq!(
        f.roster.creation_state(&ended),
        t(Lang::En, Words::BotsCreateRoleMissing)
    );
    let _ = f.commands.try_iter().count();

    // Retry, by the request alone.
    assert!(
        f.roster
            .press_unfinished(creation_retry_key(stuck.request_id))
    );
    match f.commands.try_recv().expect("a retry") {
        Command::Write {
            bot,
            request,
            command,
        } => {
            assert_eq!((bot, request), (stuck.bot_id, stuck.request_id));
            assert_eq!(
                *command,
                BotCommand::RetryBotCreation {
                    request_id: stuck.request_id
                }
            );
        }
        _ => panic!("a write"),
    }
    assert!(
        !f.roster.retry(stuck.request_id),
        "a second press sends nothing"
    );

    // Abandon is asked about first; confirmed, it is sent by the request.
    assert!(
        f.roster
            .press_unfinished(creation_abandon_key(ended.request_id))
    );
    f.nothing_asked();
    assert_eq!(
        f.roster.take_abandon_ask(),
        Some((ended.request_id, "CFO".to_owned()))
    );
    assert!(f.roster.abandon(ended.request_id));
    let Ok(Command::Write { command, .. }) = f.commands.try_recv() else {
        panic!("an abandon");
    };
    assert_eq!(
        *command,
        BotCommand::AbandonBotCreation {
            request_id: ended.request_id
        }
    );
    let page = koru_ai_core::bots::BotPage {
        workspace: f.home,
        document: koru_ai_core::DocumentId::new(),
    };
    let mut abandoned = ended.clone();
    abandoned.stage = BotCreationStage::Abandoned;
    abandoned.left_behind = Some(koru_ai_core::bots::BotCreationLeftovers {
        role_page: Some(page.clone()),
        folder: None,
    });
    f.answers
        .send(Answer::Wrote {
            bot: ended.bot_id,
            request: ended.request_id,
            result: Ok(BotResponse::Creation {
                creation: abandoned,
            }),
        })
        .unwrap();
    assert!(f.roster.maintain());
    assert_eq!(f.roster.creations().len(), 1, "no longer unfinished");
    assert!(f.roster.abandoned().is_some(), "what it left is said");
    let frame = frame_of(&f.roster);
    assert!(frame.contains(OPEN_LEFT_PAGE));
    assert!(f.roster.press_unfinished(OPEN_LEFT_PAGE));
    assert_eq!(f.roster.take_open_page(), Some(page));

    // **The heading heads unfinished creations only, and an abandoned
    // creation's note goes with the next listing** (the third window run:
    // the note stayed under an empty *Unfinished* heading, beside a Bot of
    // that name made since). The last unfinished one's Retry finishes it,
    // as `retry_bot_creation` answers: the note, and no heading over it.
    let mut made = stuck.clone();
    made.stage = BotCreationStage::Completed;
    f.answers
        .send(Answer::Wrote {
            bot: stuck.bot_id,
            request: stuck.request_id,
            result: Ok(BotResponse::Creation { creation: made }),
        })
        .unwrap();
    assert!(f.roster.maintain());
    assert!(f.roster.creations().is_empty());
    let frame = frame_of(&f.roster);
    assert!(
        frame.contains(ABANDONED_LINES[0]),
        "what it came to is said"
    );
    assert!(!frame.contains(UNFINISHED_HEADING), "no empty heading");
    // The roster lists again — a Bot made, a re-show: the workspace without
    // it, and the note leaves.
    f.roster.owe_lifecycle_refresh();
    f.roster.maintain();
    // The latest listing asked: a made Bot is listed again too.
    let next = f
        .commands
        .try_iter()
        .filter_map(|command| match command {
            Command::List { seq, .. } => Some(seq),
            _ => None,
        })
        .last()
        .expect("the roster lists again");
    // The Bots and the creations, as `List` answers both.
    assert!(f.answer(next, Ok(Vec::new())));
    assert!(f.roster.abandoned().is_none(), "said once");
    let frame = frame_of(&f.roster);
    assert!(!frame.contains(ABANDONED_LINES[0]));
    assert!(!frame.contains(UNFINISHED_HEADING));
}

/// **A failed read of the unfinished creations keeps what was listed**, and
/// an answer for an older listing or another workspace is not taken.
#[test]
fn a_stale_or_failed_creations_answer_keeps_what_was_listed() {
    let mut f = fixture();
    f.roster.set_shown(true);
    f.roster.maintain();
    let seq = f.asked();
    f.answer(seq, Ok(Vec::new()));
    let stuck = unfinished(f.home, "Scout", true);
    f.answers
        .send(Answer::Creations {
            seq,
            workspace: f.home,
            result: Ok(Listing::all(vec![stuck.clone()])),
        })
        .unwrap();
    f.roster.maintain();
    for (seq, workspace, result) in [
        (seq, f.home, Err(Failure::lost())),
        (seq.wrapping_add(7), f.home, Ok(Listing::all(Vec::new()))),
        (seq, WorkspaceId::new(), Ok(Listing::all(Vec::new()))),
    ] {
        f.answers
            .send(Answer::Creations {
                seq,
                workspace,
                result,
            })
            .unwrap();
        f.roster.maintain();
        assert_eq!(
            f.roster
                .creations()
                .iter()
                .map(|creation| creation.request_id)
                .collect::<Vec<_>>(),
            [stuck.request_id]
        );
    }
}

/// **A creation retried from the Unfinished group is followed until it
/// finishes**: while it moves and the roster is shown, the roster lists
/// again on the create form's bounded clock; once the owner no longer lists
/// it as unfinished it leaves the group. An Abandon of one that finished
/// meanwhile — `abandon_bot_creation` answers a completed creation
/// `request_conflict` — says it was created, not that the request differed.
#[test]
fn a_retried_creation_is_followed_until_it_finishes() {
    let mut f = fixture();
    f.roster.set_shown(true);
    f.roster.maintain();
    let seq = f.asked();
    let stuck = unfinished(f.home, "Scout", true);
    let mut moving = stuck.clone();
    moving.stage = BotCreationStage::Pending;
    moving.reason = None;
    moving.retryable = false;
    for (listed, seq) in [(stuck.clone(), seq)] {
        f.answers
            .send(Answer::Listed {
                seq,
                workspace: f.home,
                result: Ok(Vec::new()),
            })
            .unwrap();
        f.answers
            .send(Answer::Creations {
                seq,
                workspace: f.home,
                result: Ok(Listing::all(vec![listed])),
            })
            .unwrap();
    }
    f.roster.maintain();
    let _ = f.commands.try_iter().count();
    assert!(f.roster.retry(stuck.request_id));
    let _ = f.commands.try_iter().count();
    f.answers
        .send(Answer::Wrote {
            bot: stuck.bot_id,
            request: stuck.request_id,
            result: Ok(BotResponse::Creation {
                creation: moving.clone(),
            }),
        })
        .unwrap();
    f.roster.maintain();
    f.roster.maintain();
    let seq = f.asked();
    f.answers
        .send(Answer::Listed {
            seq,
            workspace: f.home,
            result: Ok(Vec::new()),
        })
        .unwrap();
    f.answers
        .send(Answer::Creations {
            seq,
            workspace: f.home,
            result: Ok(Listing::all(vec![moving.clone()])),
        })
        .unwrap();
    f.roster.maintain();
    assert!(f.roster.awaiting(), "a moving creation keeps the clock");
    std::thread::sleep(std::time::Duration::from_millis(300));
    f.roster.maintain();
    let seq = f.asked();
    // Finished: the owner lists the Bot, and no unfinished creation.
    let made = bot(stuck.bot_id, f.home, "Scout", false);
    f.answers
        .send(Answer::Listed {
            seq,
            workspace: f.home,
            result: Ok(vec![made.clone()]),
        })
        .unwrap();
    f.answers
        .send(Answer::Creations {
            seq,
            workspace: f.home,
            result: Ok(Listing::all(Vec::new())),
        })
        .unwrap();
    f.roster.maintain();
    assert!(f.roster.creations().is_empty(), "it left the group");
    assert_eq!(f.ids(), vec![made.id], "and its Bot is listed");
    let _ = f.commands.try_iter().count();
    f.roster.set_shown(false);
    assert!(!f.roster.awaiting(), "no clock once nothing moves");
}

/// **An Abandon or a Retry answered `request_conflict` reads the creation,
/// and its stage speaks** (the second review's item 5). The owner answers
/// it for more than a creation that was made: `abandon_creation` for one
/// that finished either way — made, or rejected before it made anything —
/// and `abandon_bot_creation` and `advance_bot_creation` when the record
/// moved between their read and their write. The roster says *Created* only
/// when the owner's read says it was made.
#[test]
fn a_creation_conflict_reads_the_creation_and_its_stage_speaks() {
    for (stage, said) in [
        (BotCreationStage::Completed, Some(Words::BotsCreateCreated)),
        (
            BotCreationStage::Rejected,
            Some(Words::BotsUnfinishedRejected),
        ),
        (BotCreationStage::Incomplete, None),
    ] {
        let mut g = fixture();
        g.roster.set_shown(true);
        g.roster.maintain();
        let seq = g.asked();
        let other = unfinished(g.home, "CFO", true);
        g.answers
            .send(Answer::Listed {
                seq,
                workspace: g.home,
                result: Ok(Vec::new()),
            })
            .unwrap();
        g.answers
            .send(Answer::Creations {
                seq,
                workspace: g.home,
                result: Ok(Listing::all(vec![other.clone()])),
            })
            .unwrap();
        g.roster.maintain();
        let _ = g.commands.try_iter().count();
        assert!(g.roster.abandon(other.request_id));
        let _ = g.commands.try_iter().count();
        g.answers
            .send(Answer::Wrote {
                bot: other.bot_id,
                request: other.request_id,
                result: Err(Failure::Refused("request_conflict".into())),
            })
            .unwrap();
        g.roster.maintain();
        assert_ne!(
            g.roster.creation_refused(),
            Some(Words::BotsCreateCreated),
            "{stage:?}: nothing claimed before the read"
        );
        let read = g
            .commands
            .try_iter()
            .find_map(|command| match command {
                Command::Write {
                    request, command, ..
                } => Some((request, *command)),
                _ => None,
            })
            .expect("the creation is read");
        assert_eq!(
            read,
            (
                other.request_id,
                BotCommand::ReadBotCreation {
                    request_id: other.request_id
                }
            )
        );
        assert!(g.roster.creation_acting(other.request_id), "{stage:?}");
        let mut now = other.clone();
        now.stage = stage;
        g.answers
            .send(Answer::Wrote {
                bot: other.bot_id,
                request: other.request_id,
                result: Ok(BotResponse::Creation { creation: now }),
            })
            .unwrap();
        g.roster.maintain();
        assert_eq!(g.roster.creation_refused(), said, "{stage:?}");
        assert_eq!(
            g.roster.creations().is_empty(),
            stage != BotCreationStage::Incomplete,
            "{stage:?}"
        );
    }
}

/// **An Unarchive that answered takes its row with it at once**, as the
/// Trash's Restore does: a late second press sends nothing the owner would
/// refuse (`require_source`).
#[test]
fn an_unarchive_that_answered_leaves_the_archived_filter_at_once() {
    let mut f = fixture();
    f.shown_with(Vec::new());
    assert!(f.roster.press_archived(ARCHIVED_TOGGLE));
    f.roster.maintain();
    let seq = archived_asked(&f);
    let mut known = f.bot("Scout");
    known.lifecycle = BotLifecycle::Archived;
    let archive = BotRequestId::mint();
    known.held_by = Some(koru_ai_core::bots::BotLifecycleHolder {
        request_id: archive,
        kind: BotLifecycleKind::Archive,
        completed_at_ms: 7,
    });
    f.answers
        .send(Answer::Lifecycle {
            seq,
            workspace: f.home,
            lifecycle: BotLifecycle::Archived,
            result: Ok(vec![known.clone()]),
        })
        .unwrap();
    f.roster.maintain();
    assert!(f.roster.unarchive(known.id));
    let request = f
        .commands
        .try_iter()
        .find_map(|command| match command {
            Command::Write { request, .. } => Some(request),
            _ => None,
        })
        .expect("a Restore");
    f.answers
        .send(Answer::Wrote {
            bot: known.id,
            request,
            result: Ok(BotResponse::Lifecycle {
                operation: koru_ai_core::bots::BotLifecycleProgress {
                    request_id: request,
                    bot_id: known.id,
                    kind: BotLifecycleKind::Restore,
                    chat_id: None,
                    source_request_id: Some(archive),
                    stage: BotLifecycleStage::Completed,
                    refusal: None,
                    members: Vec::new(),
                    left_in_place: Vec::new(),
                    routines_needing_access: Vec::new(),
                    routines_still_on: Vec::new(),
                },
            }),
        })
        .unwrap();
    f.roster.maintain();
    assert!(f.roster.archived().is_empty(), "its row is gone at once");
    assert!(!f.roster.unarchive(known.id), "a late second press");
    assert!(
        !f.commands
            .try_iter()
            .any(|command| matches!(command, Command::Write { .. })),
        "no second Restore"
    );
}

/// **An Unarchive Koru AI did not answer, or refused because it was done
/// already**, is never said as not unarchived: the real link reads a lost
/// connection as unanswered, and `request_conflict` and `revision_conflict`
/// say it was restored already or moved; the lists read again say which.
#[test]
fn an_unarchive_whose_outcome_is_unknown_is_never_said_as_refused() {
    use crate::bots::link::{Said, wrote};
    for (result, words) in [
        (
            wrote(Err(Said::new("gateway_unavailable", true))),
            Words::BotsErrUnreachable,
        ),
        (
            Err(Failure::Refused("request_conflict".into())),
            Words::BotsErrRestoreConflict,
        ),
        (
            Err(Failure::Refused("revision_conflict".into())),
            Words::BotsErrRestoreConflict,
        ),
    ] {
        let mut f = fixture();
        f.shown_with(Vec::new());
        assert!(f.roster.press_archived(ARCHIVED_TOGGLE));
        f.roster.maintain();
        let seq = archived_asked(&f);
        let mut known = f.bot("Scout");
        known.lifecycle = BotLifecycle::Archived;
        known.held_by = Some(koru_ai_core::bots::BotLifecycleHolder {
            request_id: BotRequestId::mint(),
            kind: BotLifecycleKind::Archive,
            completed_at_ms: 7,
        });
        f.answers
            .send(Answer::Lifecycle {
                seq,
                workspace: f.home,
                lifecycle: BotLifecycle::Archived,
                result: Ok(vec![known.clone()]),
            })
            .unwrap();
        f.roster.maintain();
        assert!(f.roster.unarchive(known.id));
        let request = f
            .commands
            .try_iter()
            .find_map(|command| match command {
                Command::Write { request, .. } => Some(request),
                _ => None,
            })
            .expect("a Restore");
        f.answers
            .send(Answer::Wrote {
                bot: known.id,
                request,
                result,
            })
            .unwrap();
        f.roster.maintain();
        assert_eq!(f.roster.unarchive_refused, Some(words));
        f.roster.maintain();
        assert!(
            f.commands
                .try_iter()
                .any(|command| matches!(command, Command::Lifecycle { .. })),
            "the lists are read again"
        );
    }
}

/// **The keyboard walks a Bot's running and Needs-you sub-rows too**, as
/// the pointer and an assistive technology press them (the second
/// review's item 10): under their Bot's row, in the order drawn, and Enter
/// opens that conversation.
#[test]
fn activity_does_not_add_hidden_keyboard_targets() {
    let mut f = fixture();
    let scout = f.bot("Scout");
    f.shown_with(vec![scout.clone()]);
    let seq = f.activity_asked();
    f.answers
        .send(Answer::Activity {
            seq,
            workspace: f.home,
            result: Ok(activity_page(
                vec![(
                    scout.id,
                    koru_ai_core::ChatId::new(),
                    BotActivityState::NeedsYou,
                )],
                false,
            )),
        })
        .unwrap();
    f.roster.maintain();
    f.roster.set_focus(scout.id);
    assert!(f.roster.key(Press::Open));
    assert_eq!(f.roster.take_wants_open().unwrap().id, scout.id);
}

/// **No Unarchive while another operation of the Bot is open**: the owner
/// would refuse it (`refuse_archived`/`bot_command_hold` in
/// `worker/bots/lifecycle.rs`).
#[test]
fn no_unarchive_while_another_operation_is_open() {
    let mut f = fixture();
    f.roster.set_shown(true);
    f.roster.maintain();
    f.asked();
    f.roster.toggle_archived();
    f.roster.maintain();
    let seq = loop {
        match f.commands.try_recv().expect("the Archived filter is asked") {
            Command::Lifecycle { seq, .. } => break seq,
            _ => continue,
        }
    };
    let mut archived = f.bot("Scout");
    archived.lifecycle = BotLifecycle::Archived;
    archived.held_by = Some(koru_ai_core::bots::BotLifecycleHolder {
        request_id: BotRequestId::mint(),
        kind: BotLifecycleKind::Archive,
        completed_at_ms: 1,
    });
    archived.open_operation = Some(koru_ai_core::bots::BotOpenLifecycle {
        request_id: BotRequestId::mint(),
        kind: BotLifecycleKind::Trash,
        chat_id: None,
        stage: koru_ai_core::bots::BotLifecycleStage::Settling,
        refusal: None,
    });
    f.answers
        .send(Answer::Lifecycle {
            seq,
            workspace: f.home,
            lifecycle: BotLifecycle::Archived,
            result: Ok(vec![archived.clone()]),
        })
        .unwrap();
    f.roster.maintain();
    assert!(!f.roster.can_unarchive(archived.id));
    assert!(!f.roster.unarchive(archived.id), "nothing sent");
    assert!(!frame_of(&f.roster).contains(unarchive_key(archived.id)));
}

/// **The roster's keyboard reaches every control it draws**, in the order
/// it draws them: the Bot rows, the Unfinished rows' Retry and Abandon, the
/// Archived toggle, then — open — each archived row and its Unarchive.
/// Enter does what the pointer's press does, through the same functions;
/// the published focus is the control the ring is on.
#[test]
fn the_keyboard_walks_unfinished_and_archived_controls_and_enter_presses_them() {
    let mut f = fixture();
    let scout = f.bot("Scout");
    f.roster.set_shown(true);
    assert!(f.roster.maintain());
    let seq = f.asked();
    let (stuck, ended) = (
        unfinished(f.home, "Writer", true),
        unfinished(f.home, "CFO", false),
    );
    f.answers
        .send(Answer::Listed {
            seq,
            workspace: f.home,
            result: Ok(vec![scout.clone()]),
        })
        .unwrap();
    f.answers
        .send(Answer::Creations {
            seq,
            workspace: f.home,
            result: Ok(Listing::all(vec![stuck.clone(), ended.clone()])),
        })
        .unwrap();
    assert!(f.roster.maintain());
    let _ = f.commands.try_iter().count();
    assert!(f.roster.focus_first());
    let walk = [
        row_key(scout.id),
        more_key(scout.id),
        creation_retry_key(stuck.request_id),
        creation_abandon_key(stuck.request_id),
        creation_abandon_key(ended.request_id),
    ];
    assert_eq!(f.roster.keyboard_stops(), walk);
    for (at, key) in walk.iter().enumerate() {
        assert_eq!(f.roster.focus(), Some(*key), "stop {at}");
        f.roster.key(Press::Down);
    }
    // Every stop is drawn: the keyboard never lands on what is not there.
    let frame = frame_of(&f.roster);
    assert!(walk.iter().all(|key| frame.contains(*key)));
    // The heading menu opens the Archived filter.
    assert!(f.roster.toggle_archived());
    assert!(f.roster.archived_open());
    f.roster.maintain();
    let seq = archived_asked(&f);
    let mut archived = f.bot("Older");
    archived.lifecycle = BotLifecycle::Archived;
    let archive = BotRequestId::mint();
    archived.held_by = Some(koru_ai_core::bots::BotLifecycleHolder {
        request_id: archive,
        kind: BotLifecycleKind::Archive,
        completed_at_ms: 7,
    });
    f.answers
        .send(Answer::Lifecycle {
            seq,
            workspace: f.home,
            lifecycle: BotLifecycle::Archived,
            result: Ok(vec![archived.clone()]),
        })
        .unwrap();
    assert!(f.roster.maintain());
    assert_eq!(
        f.roster.focus(),
        Some(creation_abandon_key(ended.request_id)),
        "kept on the last unfinished action"
    );
    assert!(f.roster.key(Press::Down));
    assert_eq!(f.roster.focus(), Some(archived_key(archived.id)));
    assert!(f.roster.key(Press::Down));
    assert_eq!(f.roster.focus(), Some(more_key(archived.id)));
    assert!(f.roster.key(Press::Down));
    assert_eq!(f.roster.focus(), Some(unarchive_key(archived.id)));
    // Enter on Unarchive sends the Restore naming the Archive.
    assert!(f.roster.key(Press::Open));
    let sent = f.commands.try_iter().find_map(|command| match command {
        Command::Write { command, .. } => Some(*command),
        _ => None,
    });
    assert!(
        matches!(sent, Some(BotCommand::Restore { source_request_id, .. }) if source_request_id == archive),
        "{sent:?}"
    );
    // Its Unarchive is not drawn while it is on its way: the keyboard
    // lands on a control that is.
    assert_ne!(f.roster.focus(), Some(unarchive_key(archived.id)));
    // Up from the archived row, back through the Unfinished controls; Enter
    // on Retry retries it by its request.
    f.roster.set_focus(scout.id);
    assert!(f.roster.key(Press::Down));
    assert!(f.roster.key(Press::Down));
    assert_eq!(f.roster.focus(), Some(creation_retry_key(stuck.request_id)));
    assert!(f.roster.key(Press::Open));
    assert!(
        f.commands.try_iter().any(|command| matches!(
            command,
            Command::Write { command, .. }
                if matches!(*command, BotCommand::RetryBotCreation { request_id } if request_id == stuck.request_id)
        )),
        "Retry went"
    );
}

/// **The Unfinished group never cuts silently**: a listing that stopped at
/// its page limit with the owner holding more says so under the rows.
#[test]
fn unfinished_creations_past_one_listing_say_there_are_more() {
    let mut f = fixture();
    f.roster.set_shown(true);
    assert!(f.roster.maintain());
    let seq = f.asked();
    f.answers
        .send(Answer::Listed {
            seq,
            workspace: f.home,
            result: Ok(Vec::new()),
        })
        .unwrap();
    f.answers
        .send(Answer::Creations {
            seq,
            workspace: f.home,
            result: Ok(Listing {
                items: vec![unfinished(f.home, "Scout", true)],
                more: true,
            }),
        })
        .unwrap();
    assert!(f.roster.maintain());
    assert!(f.roster.creations_more());
    assert!(frame_of(&f.roster).contains(UNFINISHED_MORE));
    for lang in Lang::ALL {
        assert!(!t(lang, Words::BotsUnfinishedMore).trim().is_empty());
    }
}

/// **The activity read is what is running now only while it is fresh**
/// (QUESTIONS O46: the question before an Archive or a Trash sends nothing
/// to find out). Answered by `ListActivity` (`list_activity`,
/// `apps/koru-ai-server/src/worker/bots/reads.rs`, through the real link):
/// it counts; not once a Bot tab's work moved (a read owed), while that
/// read is on its way, once it fails, once the roster is hidden, or once it
/// is older than `ACTIVITY_FRESH`.
#[test]
fn the_activity_counts_as_running_now_only_while_fresh() {
    let mut f = fixture();
    let scout = f.bot("Scout");
    let now = std::time::Instant::now();
    assert!(f.roster.activity_now(now).is_none(), "never read");
    f.shown_with(vec![scout.clone()]);
    let seq = f.activity_asked();
    assert!(f.roster.activity_now(now).is_none(), "on its way");
    assert!(f.roster.take_activity(
        seq,
        f.home,
        Ok(activity_page(
            vec![(scout.id, scout.main_chat, BotActivityState::Running)],
            false
        ))
    ));
    let now = std::time::Instant::now();
    let (entries, truncated) = f.roster.activity_now(now).expect("fresh");
    assert_eq!(entries.len(), 1);
    assert!(!truncated);
    assert!(
        f.roster
            .activity_now(now + ACTIVITY_FRESH + std::time::Duration::from_secs(1))
            .is_none(),
        "too old"
    );
    // A Bot tab saw its work move: the read is owed, so not what runs now.
    f.roster.owe_activity();
    assert!(f.roster.activity_now(now).is_none(), "owed");
    f.roster.maintain();
    let again = f.activity_asked();
    assert!(f.roster.take_activity(again, f.home, Err(Failure::lost())));
    assert_eq!(f.roster.activity().len(), 1, "the rows keep what was shown");
    assert!(
        f.roster.activity_now(now).is_none(),
        "a failed read knows nothing"
    );
    // Hidden: nothing tells it what moved.
    f.roster
        .activity_read_for_test(Vec::new(), false, std::time::Instant::now());
    assert!(f.roster.activity_now(std::time::Instant::now()).is_some());
    f.roster.set_shown(false);
    assert!(
        f.roster.activity_now(std::time::Instant::now()).is_none(),
        "hidden"
    );
}

/// **An archived row's *Unarchive {name}* is published** as a button under
/// its row, pressable — and a roster with nothing unfinished draws no empty
/// Unfinished group (the first window run: an 8 px element under every
/// roster). Listed as `list_lifecycle` answers, `held_by` naming the Archive.
#[test]
fn an_archived_rows_unarchive_is_published_and_no_empty_group_is_drawn() {
    let mut f = fixture();
    f.shown_with(Vec::new());
    let frame = frame_of(&f.roster);
    assert!(
        frame.named("Bots unfinished").next().is_none(),
        "nothing unfinished, no group"
    );
    assert!(f.roster.press_archived(ARCHIVED_TOGGLE));
    f.roster.maintain();
    let seq = archived_asked(&f);
    let mut known = f.bot("Scout");
    known.lifecycle = BotLifecycle::Archived;
    known.held_by = Some(koru_ai_core::bots::BotLifecycleHolder {
        request_id: BotRequestId::mint(),
        kind: BotLifecycleKind::Archive,
        completed_at_ms: 7,
    });
    f.answers
        .send(Answer::Lifecycle {
            seq,
            workspace: f.home,
            lifecycle: BotLifecycle::Archived,
            result: Ok(vec![known.clone()]),
        })
        .unwrap();
    f.roster.maintain();
    let tree = crate::panes::explore::accessibility::roster_tree(&f.roster);
    fn find(
        nodes: &[koru_workspace_host::accessibility::SemanticNode],
        label: &str,
    ) -> Option<koru_workspace_host::accessibility::SemanticNode> {
        nodes.iter().find_map(|node| {
            (node.label.as_deref() == Some(label))
                .then(|| node.clone())
                .or_else(|| find(&node.children, label))
        })
    }
    let unarchive = find(&tree, "Unarchive Scout").expect("Unarchive is published");
    assert_eq!(unarchive.role, accesskit::Role::Button);
    assert!(unarchive.actions.contains(&accesskit::Action::Click));
}

// ------------------------------------------------ pause all Bots (M8)

impl Fixture {
    /// The read of the team pause the roster just sent: its sequence.
    fn team_asked(&self) -> u64 {
        loop {
            match self.commands.try_recv().expect("a team read was sent") {
                Command::TeamPause { seq } => return seq,
                Command::List { .. } | Command::Activity { .. } | Command::ListChats { .. } => {
                    continue;
                }
                _ => panic!("a roster only lists, reads activity and the team pause"),
            }
        }
    }

    fn team_read(&mut self, seq: u64, revision: u64, paused: bool, acknowledged: bool) {
        self.answers
            .send(Answer::TeamPause {
                seq,
                change: None,
                result: Ok(team_view(revision, paused, acknowledged)),
            })
            .expect("the roster's end is open");
        assert!(self.roster.maintain());
        let _ = frame_of(&self.roster);
    }

    /// The change the roster just sent.
    fn team_change(&self) -> crate::bots::team_pause::Change {
        loop {
            match self.commands.try_recv().expect("a team change was sent") {
                Command::SetTeamPause { change } => return change,
                Command::List { .. }
                | Command::Activity { .. }
                | Command::TeamPause { .. }
                | Command::ListChats { .. } => {
                    continue;
                }
                _ => panic!("not a team change"),
            }
        }
    }
}

fn team_view(revision: u64, paused: bool, acknowledged: bool) -> koru_ai_core::bots::TeamPauseView {
    use koru_ai_core::bots::TeamPauseStage;
    koru_ai_core::bots::TeamPauseView {
        owner_device: koru_ai_core::bots::DeviceId::new(),
        paused,
        revision,
        stage: if acknowledged {
            TeamPauseStage::Acknowledged
        } else {
            TeamPauseStage::Pending
        },
        pending_since_ms: (!acknowledged).then_some(1),
    }
}

fn published(roster: &BotsRoster) -> Vec<String> {
    crate::panes::explore::accessibility::roster_tree(roster)
        .iter()
        .filter_map(|node| node.label.clone())
        .collect()
}

/// Cohort `m8_ui_team_pause`: the roster reads the team pause when shown
/// and draws the control first. *Pause all Bots* asks before anything is
/// sent; the yes sends one change at the revision read; the control then
/// says *Pausing…*, is not a keyboard stop, and stays so until the pause is
/// confirmed. Paused, each row says so, a Bot paused on its own keeping its
/// own word; *Resume all Bots* sends at once.
#[test]
fn m8_ui_team_pause_the_roster_draws_the_control_and_never_an_unconfirmed_state() {
    use crate::bots::team_pause::TeamState;
    let mut f = fixture();
    f.roster.set_lang(Lang::En);
    let scout = f.bot("Scout");
    let own = bot(BotId::mint(), f.home, "Planner", true);
    f.shown_with(vec![scout.clone(), own.clone()]);
    // Nothing known yet: no control, and the first stop is the first Bot.
    assert!(frame_of(&f.roster).node(TEAM_CONTROL).is_none());
    assert_eq!(f.roster.keyboard_stops().first(), Some(&row_key(scout.id)));

    let seq = f.team_asked();
    f.team_read(seq, 0, false, true);
    assert!(frame_of(&f.roster).node(TEAM_CONTROL).is_none());
    assert!(frame_of(&f.roster).node(TEAM_LINE).is_none());
    assert_eq!(
        f.roster.team().control().unwrap().words,
        Words::BotsTeamPauseAll
    );
    assert_eq!(f.roster.keyboard_stops().first(), Some(&row_key(scout.id)));
    // The keyboard still enters on a Bot; the control is one Up away.
    assert!(f.roster.focus_first());
    assert_eq!(f.roster.focus(), Some(row_key(scout.id)));
    assert!(f.roster.key(Press::Up));
    assert_eq!(f.roster.focus(), Some(row_key(scout.id)));

    // Enter on it asks first, and sends nothing.
    while f.commands.try_recv().is_ok() {}
    assert!(f.roster.press_team());
    assert!(f.roster.take_team_pause_ask());
    assert!(!f.roster.take_team_pause_ask(), "taken once");
    f.nothing_asked();
    assert_eq!(f.roster.team().state(), TeamState::NotPaused);

    // The yes.
    assert!(f.roster.pause_team_confirmed());
    let change = f.team_change();
    assert_eq!((change.paused, change.expected), (true, 0));
    assert_eq!(f.roster.team().state(), TeamState::Pausing);
    let labels = published(&f.roster);
    assert_eq!(
        f.roster.team().control().unwrap().words,
        Words::BotsTeamPausing
    );
    assert!(labels.contains(&"Waiting for Koru on this computer to confirm.".to_owned()));
    assert!(!labels.contains(&"Pause all bots".to_owned()));
    assert!(!labels.contains(&"Resume all bots".to_owned()));
    assert!(
        !f.roster.keyboard_stops().contains(&TEAM_CONTROL),
        "a disabled control is no keyboard stop"
    );
    assert!(!f.roster.press_team(), "and a press of it does nothing");
    assert!(
        f.roster.awaiting(),
        "the window keeps waking while it waits"
    );
    // The rows do not say paused before it is confirmed.
    assert_eq!(
        f.roster.accessible_name(&RosterBot::from(scout.clone())),
        "Scout"
    );

    // The owner committed it; the computer's Koru has not confirmed.
    f.answers
        .send(Answer::TeamPause {
            seq: 0,
            change: Some(change.request),
            result: Ok(team_view(1, true, false)),
        })
        .unwrap();
    assert!(f.roster.maintain());
    assert_eq!(f.roster.team().state(), TeamState::Pausing);
    // It is read again on its clock (250 ms doubling), and then confirmed.
    std::thread::sleep(std::time::Duration::from_millis(650));
    assert!(f.roster.maintain());
    let seq = f.team_asked();
    f.team_read(seq, 1, true, true);
    assert_eq!(f.roster.team().state(), TeamState::Paused);
    let labels = published(&f.roster);
    assert_eq!(
        f.roster.team().control().unwrap().words,
        Words::BotsTeamResumeAll
    );
    assert!(labels.contains(&"All Bots are paused. Nothing new will start.".to_owned()));
    assert_eq!(
        f.roster.accessible_name(&RosterBot::from(scout.clone())),
        "Scout, paused with the team"
    );
    assert_eq!(
        f.roster.accessible_name(&RosterBot::from(own.clone())),
        "Planner, paused",
        "a Bot paused on its own keeps its own word"
    );

    // Resume sends at once, at the revision read, and asks nothing.
    assert!(f.roster.press_team());
    assert!(!f.roster.take_team_pause_ask());
    let change = f.team_change();
    assert_eq!((change.paused, change.expected), (false, 1));
    assert_eq!(
        f.roster.team().control().unwrap().words,
        Words::BotsTeamResuming
    );
    f.answers
        .send(Answer::TeamPause {
            seq: 0,
            change: Some(change.request),
            result: Ok(team_view(2, false, true)),
        })
        .unwrap();
    assert!(f.roster.maintain());
    assert_eq!(f.roster.team().state(), TeamState::NotPaused);
    assert_eq!(f.roster.accessible_name(&RosterBot::from(scout)), "Scout");
}

/// Cohort `m8_ui_team_pause`: a hidden roster reads nothing and keeps no
/// clock for the team pause; shown again, it reads once. With no Bot listed
/// the control is absent unless every Bot is paused, so a paused team can
/// always be resumed from here.
#[test]
fn m8_ui_team_pause_a_hidden_roster_reads_nothing() {
    let mut f = fixture();
    f.roster.set_lang(Lang::En);
    assert!(!f.roster.maintain());
    assert!(f.commands.try_recv().is_err(), "hidden: nothing is asked");
    f.shown_with(Vec::new());
    let seq = f.team_asked();
    f.team_read(seq, 0, false, true);
    assert!(
        frame_of(&f.roster).node(TEAM_CONTROL).is_none(),
        "no Bot and nothing paused: nothing to pause"
    );
    assert!(!f.roster.keyboard_stops().contains(&TEAM_CONTROL));
    while f.commands.try_recv().is_ok() {}
    f.roster.set_shown(false);
    assert!(!f.roster.maintain());
    assert!(
        f.commands.try_recv().is_err(),
        "hidden again: nothing is asked"
    );
    assert!(!f.roster.awaiting());
    // Shown again it reads once; every Bot is paused, so the control shows.
    f.roster.set_shown(true);
    assert!(f.roster.maintain());
    let seq = f.team_asked();
    f.team_read(seq, 1, true, true);
    assert!(frame_of(&f.roster).node(TEAM_CONTROL).is_none());
    assert_eq!(
        f.roster.team().control().unwrap().words,
        Words::BotsTeamResumeAll
    );
    assert!(!f.roster.keyboard_stops().contains(&TEAM_CONTROL));
}

/// **A Bot asked to be shown before the list holds it lands when the list
/// arrives** (2026-11-25): `Ctrl+Shift+E` in a Bot tab can come before the
/// roster's first answer, and the selection is not lost to it.
#[test]
fn a_bot_revealed_before_the_listing_is_selected_when_it_arrives() {
    let mut f = fixture();
    let (a, b) = (f.bot("A"), f.bot("B"));
    f.roster.set_shown(true);
    assert!(f.roster.maintain());
    let seq = f.asked();
    assert!(!f.roster.reveal(b.id), "not listed yet");
    assert!(f.answer(seq, Ok(vec![a.clone(), b.clone()])));
    assert_eq!(f.roster.selected(), Some(b.id));
    assert_eq!(f.roster.focus(), Some(row_key(b.id)));
}

/// A shown roster with a `Running` Bot activity schedules a bounded re-read so
/// background work (such as a scheduled Routine) clears automatically once it
/// stops, and drops the timer again when nothing runs.
#[test]
fn running_activity_schedules_bounded_reread_until_work_stops() {
    let mut f = fixture();
    let bot = f.bot("Scout");
    f.shown_with(vec![bot.clone()]);
    let seq = f.activity_asked();
    let workspace = f.roster.workspace.unwrap();
    assert!(f.roster.take_activity(
        seq,
        workspace,
        Ok(BotActivityPage {
            rooms: vec![],
            entries: vec![BotActivity {
                bot_id: bot.id,
                chat_id: bot.main_chat,
                state: BotActivityState::Running,
            }],
            truncated: false,
            next_cursor: None,
        }),
    ));
    assert!(
        f.roster.activity_deadline().is_some(),
        "running Bot arms a bounded re-read"
    );
    // Expire the bounded re-read clock: maintain asks for activity again.
    f.roster.activity_next = Some(std::time::Instant::now());
    assert!(f.roster.maintain());
    let seq = f.activity_asked();
    assert!(f.roster.take_activity(
        seq,
        workspace,
        Ok(BotActivityPage {
            rooms: vec![],
            entries: Vec::new(),
            truncated: false,
            next_cursor: None,
        }),
    ));
    assert_eq!(
        f.roster.activity_deadline(),
        None,
        "idle roster drops the activity re-read timer"
    );
}

#[test]
fn ambient_face_ticks_reuse_cached_roster_layout_and_state_changes_invalidate() {
    // The cache key includes the UI font. Another roster test temporarily
    // selects Inter, which would legitimately invalidate layout between draws.
    let _theme = crate::tests::lock_theme();
    let mut f = fixture();
    let bot = f.bot("Scout");
    f.shown_with(vec![bot.clone()]);
    let mut clock = koru_draw::face::FaceClock::new();
    let t0 = std::time::Instant::now();
    clock.set_working(true, t0);
    f.roster.set_faces(&clock, &[bot.id]);

    let mut scene = vello::Scene::new();
    crate::input_engine::with(|engine| {
        f.roster.draw(
            &mut scene,
            vello::kurbo::Affine::IDENTITY,
            engine,
            area(),
            top(),
        );
    });
    let after_first = f.roster.work().layouts;
    assert!(after_first >= 1, "first draw populates cached layout");

    // Repeated face clock updates and draws hit the cached frame without relayout.
    f.roster.set_faces(&clock, &[bot.id]);
    crate::input_engine::with(|engine| {
        f.roster.draw(
            &mut scene,
            vello::kurbo::Affine::IDENTITY,
            engine,
            area(),
            top(),
        );
    });
    assert_eq!(
        f.roster.work().layouts,
        after_first,
        "ambient face tick reuses cached layout"
    );

    // Changing selection invalidates the cached layout cleanly.
    f.roster.selected = Some(bot.id);
    crate::input_engine::with(|engine| {
        f.roster.draw(
            &mut scene,
            vello::kurbo::Affine::IDENTITY,
            engine,
            area(),
            top(),
        );
    });
    assert_eq!(
        f.roster.work().layouts,
        after_first + 1,
        "selection change invalidates cached layout"
    );

    // Cached layout produces a tight partial patch for the working Bot's face.
    let patches = crate::input_engine::with(|engine| {
        f.roster.ambient_face_patches(
            area(),
            top(),
            koru_draw::theme::p().pane_bg,
            engine,
            1.0,
            1200,
            800,
        )
    })
    .expect("warm cached layout produces face patch");
    assert_eq!(patches.len(), 1);
    assert!(
        patches[0].width <= 50 && patches[0].height <= 50,
        "expected tight ~42x42 face patch, got {}x{}",
        patches[0].width,
        patches[0].height
    );

    // Keyboard focus ring on the working row falls back to full redraw.
    f.roster.focus = Some(row_key(bot.id));
    crate::input_engine::with(|engine| {
        f.roster.draw(
            &mut scene,
            vello::kurbo::Affine::IDENTITY,
            engine,
            area(),
            top(),
        );
    });
    let focused_patches = crate::input_engine::with(|engine| {
        f.roster.ambient_face_patches(
            area(),
            top(),
            koru_draw::theme::p().pane_bg,
            engine,
            1.0,
            1200,
            800,
        )
    });
    assert!(
        focused_patches.is_none(),
        "focus ring on working row falls back to full redraw"
    );
}

#[test]
fn all_threads_exposes_card_count_to_the_keyboard_and_native_roster_tree() {
    use koru_ai_core::bots::queue::{Count, Rows, Stamp};
    let _theme = crate::tests::lock_theme();
    let Fixture {
        mut roster, home, ..
    } = fixture();
    let id = BotId::mint();
    let count = Count {
        to_answer: 4,
        to_read: 2,
    };
    roster.set_scope(Some(Scope {
        owner: 1,
        profile: uuid::Uuid::new_v4(),
        workspace: home,
    }));
    let snapshot = crate::bots_hub::Snapshot {
        progress: None,
        archived_rooms: vec![],
        room_replies: vec![],
        rooms: vec![],
        features: Default::default(),
        bots: vec![bot(id, home, "Growth", false)],
        creations: Listing::all(vec![]),
        activity: koru_ai_core::bots::BotActivityPage {
            entries: vec![],
            rooms: vec![],
            truncated: false,
            next_cursor: None,
        },
        waiting: Some(Rows {
            stamp: Stamp {
                membership: None,
                engine_boot: uuid::Uuid::new_v4(),
                assign_summary_rev: 14,
            },
            total: count,
            groups: vec![],
            listed: vec![],
            routines: vec![],
            rows: vec![],
            next: None,
        }),
    };
    roster.receive_snapshot(Update {
        snapshot: Some(std::sync::Arc::new(snapshot)),
        ..Default::default()
    });
    assert_eq!(roster.waiting_count(), Some(6));
    roster.with_input_frame(area(), top(), |_, frame| {
        // Option A compact sidebar: no dedicated Inbox row below the scope chips;
        // the compact Inbox icon-chip sits to the RIGHT of `All / Bots / Rooms`,
        // unhighlighted unless Inbox is the active tab even when waiting > 0.
        assert!(frame.rect_of("Threads avatar").is_none());
        assert!(frame.rect_of("Thread activity").is_none());
        let rooms = frame.node(inbox::ROOMS).unwrap().rect;
        let inbox_node = frame.node(ALL_THREADS).unwrap();
        let inbox = inbox_node.rect;
        assert!((inbox.y - rooms.y).abs() < 2.0, "{inbox:?} {rooms:?}");
        assert!(rooms.x + rooms.w <= inbox.x + 0.5, "{rooms:?} {inbox:?}");
        assert!(!inbox_node.state.selected);
        assert!(frame.node(inbox::CLOUD_PODS).is_none());
        assert!(frame.rect_of("Inbox count").is_some());
    });
    // Activating the Inbox tab highlights the Inbox chip; deactivating clears it.
    assert!(roster.set_queue_open(true));
    assert!(!roster.set_queue_open(true));
    roster.with_input_frame(area(), top(), |_, frame| {
        assert!(frame.node(ALL_THREADS).unwrap().state.selected);
    });
    assert!(roster.set_queue_open(false));
    roster.with_input_frame(area(), top(), |_, frame| {
        assert!(!frame.node(ALL_THREADS).unwrap().state.selected);
    });
    let stops = roster.keyboard_stops();
    let rooms_idx = stops.iter().position(|k| *k == inbox::ROOMS).unwrap();
    assert_eq!(stops.get(rooms_idx + 1), Some(&ALL_THREADS));
    assert!(!stops.contains(&inbox::CLOUD_PODS));
    assert!(roster.focus_queue());
    let tree = crate::panes::explore::accessibility::roster_tree(&roster);
    crate::bots::tests::assert_publishable("Inbox", &tree);
    assert!(
        tree.iter()
            .any(|node| node.label.as_ref().is_some_and(|s| s.contains('6')))
    );
    assert!(roster.press_key(ALL_THREADS));
    assert!(roster.take_queue());
    assert!(!roster.take_queue());
    roster.set_scope(None);
    assert!(!roster.press_key(ALL_THREADS));
    assert!(!roster.focus_queue());
}

impl BotsRoster {
    /// Hand the list a real Hub shape, without starting a gateway or
    /// creating a Room through a new-room path.
    pub(crate) fn inbox_fixture(
        &mut self,
        home: WorkspaceId,
        rooms: Vec<koru_ai_core::bots::references::RoomThread>,
        room_replies: Vec<(koru_ai_core::ChatId, u64)>,
        bots: Vec<Bot>,
        waiting: u64,
    ) {
        use koru_ai_core::bots::queue::{Count, Rows, Stamp};
        self.set_scope(Some(Scope {
            owner: 1,
            profile: uuid::Uuid::new_v4(),
            workspace: home,
        }));
        self.receive_snapshot(Update {
            snapshot: Some(std::sync::Arc::new(crate::bots_hub::Snapshot {
                progress: None,
                features: Default::default(),
                archived_rooms: vec![],
                room_replies,
                rooms,
                bots,
                creations: Listing::all(vec![]),
                activity: koru_ai_core::bots::BotActivityPage {
                    entries: vec![],
                    rooms: vec![],
                    truncated: false,
                    next_cursor: None,
                },
                waiting: Some(Rows {
                    stamp: Stamp {
                        membership: None,
                        engine_boot: uuid::Uuid::new_v4(),
                        assign_summary_rev: 1,
                    },
                    total: Count {
                        to_answer: waiting,
                        to_read: 0,
                    },
                    groups: vec![],
                    listed: vec![],
                    routines: vec![],
                    rows: vec![],
                    next: None,
                }),
            })),
            ..Default::default()
        });
    }
}

#[test]
fn inbox_results_override_frozen_counts_and_preserve_unread_chat() {
    use koru_ai_core::bots::queue::{CardId, Mark};
    let home = WorkspaceId::new();
    let cloud = bot(BotId::mint(), home, "Cloud", false);
    let id = cloud.id;
    let mut roster = BotsRoster::default();
    for pending in [true, false] {
        let mut source = BotsRoster::default();
        source.inbox_fixture(home, vec![], vec![], vec![cloud.clone()], 0);
        let mut snapshot = source.snapshot.take().unwrap();
        let queue = std::sync::Arc::get_mut(&mut snapshot)
            .unwrap()
            .waiting
            .as_mut()
            .unwrap();
        let marks = pending.then(|| Mark::Card(CardId::Result(uuid::Uuid::new_v4())));
        let group = crate::bots_hub::summarize_group(Some(id.as_uuid()), marks);
        queue.total = group.count;
        queue.groups.push(group);
        roster.set_workspace(Some(home));
        roster.receive_snapshot(Update {
            snapshot: Some(snapshot),
            ..Default::default()
        });
        #[cfg(all(windows, feature = "cloud-bot-preview"))]
        roster.update_cloud_queue(id, !pending);
        assert_eq!(roster.has_unread(id), pending);
        assert_eq!(roster.waiting_count(), Some(u64::from(pending)));
    }
    roster.set_unread([id].into());
    assert!(roster.has_unread(id));
}

#[test]
fn unread_keeps_the_open_bot_but_does_not_turn_waiting_cards_into_unread() {
    let _theme = crate::tests::lock_theme();
    let home = WorkspaceId::new();
    let mut focused = bot(BotId::mint(), home, "Quiet", false);
    focused.summary = Some(koru_ai_core::bots::BotSummary {
        generated_instructions: None,
        scope: Default::default(),
        open_requests: 2,
        pending_results: 0,
        failed_starts: 0,
        active_at_ms: 3,
        latest: None,
    });
    let paused = bot(BotId::mint(), home, "Paused", true);
    let mut roster = BotsRoster::default();
    roster.inbox_fixture(
        home,
        vec![],
        vec![],
        vec![focused.clone(), paused.clone()],
        2,
    );
    roster.set_unread([focused.id].into_iter().collect());
    assert!(roster.press_key(inbox::UNREAD));
    assert!(roster.keyboard_stops().contains(&row_key(focused.id)));
    assert!(!roster.press_key(row_key(paused.id)));
    roster.set_current_conversation(Some((focused.id, focused.main_chat)));
    roster.set_unread(Default::default());
    roster.with_input_frame(area(), top(), |_, frame| {
        assert!(frame.contains(row_key(focused.id)));
        assert!(!frame.contains(row_key(paused.id)));
        let Some(Name::Text(label)) = &frame.node(inbox::INFO).unwrap().label else {
            panic!("missing count")
        };
        assert!(label.contains('1'), "{label}");
        assert_eq!(
            frame
                .nodes
                .iter()
                .filter(|n| n.key == Some(ALL_THREADS))
                .count(),
            1
        );
    });
    roster.set_current_conversation(None);
    assert!(!roster.keyboard_stops().contains(&row_key(focused.id)));
    assert_eq!(roster.waiting_count(), Some(2));
    assert!(roster.press_key(ALL_THREADS) && roster.take_queue());
    assert!(roster.press_key(inbox::SHOW));
    assert!(roster.keyboard_stops().contains(&row_key(paused.id)));
    assert!(roster.press_key(inbox::UNREAD));
    roster.set_workspace(Some(WorkspaceId::new()));
    assert!(!roster.is_filtered());
    assert!(!BotsRoster::default().is_filtered());
}

#[test]
fn zero_waiting_still_has_one_queue_row_and_only_unread_never_hides_it() {
    let _theme = crate::tests::lock_theme();
    let mut roster = BotsRoster::default();
    roster.inbox_fixture(WorkspaceId::new(), vec![], vec![], vec![], 0);
    roster.with_input_frame(area(), top(), |_, frame| {
        assert!(frame.node(inbox::SEARCH).is_none());
        assert!(frame.node(inbox::FIELD).is_none());
        assert!(frame.node(inbox::NEW_ROOM).is_none());
        assert!(frame.node(inbox::FILTER).is_none());
        let add = frame.node(inbox::ADD).unwrap().rect;
        let options = frame.node(inbox::OPTIONS).unwrap().rect;
        let all = frame.node(inbox::ALL).unwrap().rect;
        let bots = frame.node(inbox::BOTS).unwrap().rect;
        let rooms = frame.node(inbox::ROOMS).unwrap().rect;
        let inbox_node = frame.node(ALL_THREADS).unwrap();
        let inbox = inbox_node.rect;
        assert!(frame.node(inbox::CLOUD_PODS).is_none());
        assert_eq!(all.x, frame.node(inbox::TITLE).unwrap().rect.x);
        assert!(add.x + add.w <= options.x);
        assert!(add.y + add.h <= all.y);
        assert!((inbox.y - all.y).abs() < 2.0);
        assert!(rooms.x + rooms.w <= inbox.x + 0.5, "{rooms:?} {inbox:?}");
        assert!(!inbox_node.state.selected);
        assert!(
            all.w > 30. && all.w < bots.w && all.h == 30.,
            "{all:?} {bots:?}"
        );
        assert!(frame.rect_of("Waiting cards").is_none());
        assert!(frame.rect_of("Threads avatar").is_none());
        assert!(frame.rect_of("Inbox count").is_none());
    });
    for (key, words) in [
        (inbox::ADD, Words::ChatsNew),
        (inbox::OPTIONS, Words::A11yMoreActions),
    ] {
        let (x, y) = roster.with_input_frame(area(), top(), |_, frame| {
            frame.node(key).unwrap().rect.centre()
        });
        let (_, _, label) = roster.rail_tooltip(area(), top(), x, y).unwrap();
        assert_eq!(label, t(roster.lang, words));
    }
    for filter in [
        inbox::ALL,
        inbox::UNREAD,
        inbox::BOTS,
        inbox::ROOMS,
        inbox::SEARCH,
    ] {
        assert!(roster.press_key(filter));
        roster.with_input_frame(area(), top(), |_, frame| {
            assert_eq!(
                frame
                    .nodes
                    .iter()
                    .filter(|n| n.key == Some(ALL_THREADS))
                    .count(),
                1
            );
            let Some(Name::Text(label)) = &frame.node(ALL_THREADS).unwrap().label else {
                panic!("missing queue name")
            };
            assert!(
                label.contains(t(roster.lang, Words::QueueAllDone)),
                "{label}"
            );
            assert!(frame.rect_of("Inbox count").is_none());
        });
        assert!(roster.press_key(ALL_THREADS) && roster.take_queue());
        let tree = crate::panes::explore::accessibility::roster_tree(&roster);
        crate::bots::tests::assert_publishable("filtered empty queue", &tree);
    }
}

#[test]
fn paused_and_empty_names_stay_visible_beside_the_face_in_both_directions() {
    let _theme = crate::tests::lock_theme();
    let home = WorkspaceId::new();
    let mut roster = BotsRoster::default();
    let paused = bot(BotId::mint(), home, &"Paused اختبار ".repeat(24), true);
    let quiet = bot(BotId::mint(), home, "Quiet", false);
    roster.inbox_fixture(home, vec![], vec![], vec![paused.clone(), quiet.clone()], 0);
    for lang in Lang::ALL {
        roster.lang = lang;
        for width in [182., 280.] {
            roster.with_input_frame(Rect::new(0., 0., width, 640.), 0., |_, frame| {
                let names: Vec<_> = frame
                    .nodes
                    .iter()
                    .filter(|n| n.name == "Bot name")
                    .collect();
                assert_eq!(names.len(), 2);
                for name in names {
                    let r = name.rect;
                    assert!(
                        r.w > 10. && r.x >= -0.5 && r.x + r.w <= width + 0.5,
                        "{lang:?} {width} {r:?}"
                    );
                }
                for k in [
                    inbox::ALL,
                    inbox::BOTS,
                    inbox::ROOMS,
                    inbox::ADD,
                    inbox::OPTIONS,
                ] {
                    let r = frame.node(k).unwrap().rect;
                    assert!(
                        r.w > 0. && r.x >= -0.5 && r.x + r.w <= width + 0.5,
                        "{lang:?} {width} {k:?} {r:?}"
                    );
                }
            });
        }
    }
}

#[test]
fn bot_row_has_thread_controls_and_stale_float_actions_do_not_repin() {
    use koru_workspace_host::{FloatCommand, ItemAction};
    let mut f = fixture();
    let bot = f.bot(&"λ أطلس 見本 ".repeat(20));
    let id = bot.id;
    f.roster.inbox_fixture(f.home, vec![], vec![], vec![bot], 2);
    let (x, y) = frame_of(&f.roster).node(row_key(id)).unwrap().rect.centre();
    f.roster.mouse_move(area(), top(), x, y);
    let frame = frame_of(&f.roster);
    assert!(frame.nodes.iter().all(|n| n.name != "Float Bot"));
    assert!(
        frame
            .node(Key::model(id.as_uuid().as_u128(), "bot-start-thread"))
            .is_none()
    );
    for part in ["bot-expand-threads", "bot-more"] {
        let key = Key::model(id.as_uuid().as_u128(), part);
        let (ax, ay) = frame.node(key).unwrap().rect.centre();
        assert_eq!(frame.hit_at(ax, ay), Some(key));
    }
    if !koru_window::non_activating::is_supported() {
        return;
    }
    assert!(f.roster.request_float(id, Words::SmallChatFloat, None));
    assert!(
        matches!(f.roster.take_float(), Some(FloatCommand::Item{id:uuid,action:ItemAction::Pin(None),..}) if uuid==id.as_uuid())
    );
    assert!(f.roster.set_floating(&[id.as_uuid()]));
    assert!(!f.roster.request_float(id, Words::SmallChatFloat, None));
    let current = frame_of(&f.roster);
    assert!(current.nodes.iter().all(|n| n.name != "Float Bot"));
    assert!(
        f.roster
            .accessible_name(f.roster.row(id).unwrap())
            .contains(t(f.roster.lang, Words::FloatBotActive))
    );
    assert!(f.roster.request_float(id, Words::FloatBotBack, None));
    f.roster.set_floating(&[]);
    assert!(f.roster.take_float().is_none());
    f.roster.begin_drag(id, area(), top(), x, y);
    f.roster.move_drag(area(), top(), -80., y);
    assert!(f.roster.drop_outside((-80., y), (800., 600.)));
    assert!(matches!(
        f.roster.take_float(),
        Some(FloatCommand::Item {
            action: ItemAction::Pin(Some((-80, _))),
            ..
        })
    ));
    assert!(!f.roster.pointer_active());
    f.roster.begin_drag(id, area(), top(), x, y);
    f.roster.move_drag(area(), top(), 420., y);
    assert!(!f.roster.drop_outside((420., y), (800., 600.)));
    f.roster.mouse_up();
    assert!(f.roster.take_float().is_none());
}

#[test]
fn ctrl_click_multi_selects_bots_opens_prefilled_room_and_clears_cleanly() {
    let mut f = fixture();
    let alpha = f.bot("Alpha");
    let beta = f.bot("Beta");
    let gamma = f.bot("Gamma");
    let (a, b, c) = (alpha.id, beta.id, gamma.id);
    f.roster.inbox_fixture(
        f.home,
        vec![],
        vec![],
        vec![alpha.clone(), beta.clone(), gamma.clone()],
        0,
    );
    f.roster.enable_rooms_for_test();

    let click_row = |roster: &mut BotsRoster, id: BotId, ctrl: bool| {
        let (x, y) = frame_of(roster).node(row_key(id)).unwrap().rect.centre();
        assert!(roster.mouse_down_with(area(), top(), x, y, ctrl));
    };

    // Ctrl+click toggles bots into multi-selection without opening a tab.
    click_row(&mut f.roster, a, true);
    assert_eq!(f.roster.multi_selected(), &[a]);
    assert!(f.roster.take_wants_open().is_none());
    click_row(&mut f.roster, b, true);
    assert_eq!(f.roster.multi_selected(), &[a, b]);
    click_row(&mut f.roster, c, true);
    assert_eq!(f.roster.multi_selected(), &[a, b, c]);
    // Ctrl+clicking an already-selected bot removes it.
    click_row(&mut f.roster, b, true);
    assert_eq!(f.roster.multi_selected(), &[a, c]);

    // Selection bar appears once 2+ bots are selected.
    let frame = frame_of(&f.roster);
    assert!(frame.node(MULTI_BAR_ROOM).is_some());
    assert!(frame.node(MULTI_BAR_MORE).is_some());
    assert!(frame.node(MULTI_BAR_CLEAR).is_some());

    // Right-click inside multi-selection opens multi-select menu; right-click
    // outside clears multi-selection and opens the single-bot menu.
    let (ax, ay) = frame.node(row_key(a)).unwrap().rect.centre();
    assert!(f.roster.context_menu(area(), top(), ax, ay));
    let (picked, _) = f.roster.take_multi_menu().expect("multi menu");
    assert_eq!(picked, vec![a, c]);
    assert!(f.roster.take_menu().is_none());

    let (bx, by) = frame_of(&f.roster).node(row_key(b)).unwrap().rect.centre();
    assert!(f.roster.context_menu(area(), top(), bx, by));
    assert!(f.roster.multi_selected().is_empty());
    assert!(matches!(f.roster.take_menu(), Some((Some(id), _)) if id == b));

    // Re-select and clear via Escape.
    click_row(&mut f.roster, a, true);
    click_row(&mut f.roster, b, true);
    assert_eq!(f.roster.multi_selected(), &[a, b]);
    assert!(f.roster.key(Press::Escape));
    assert!(f.roster.multi_selected().is_empty());

    // Removing a selected bot from the roster prunes it from multi-selection.
    click_row(&mut f.roster, a, true);
    click_row(&mut f.roster, c, true);
    f.roster.listed_for_test(vec![alpha.into(), beta.into()]);
    assert_eq!(f.roster.multi_selected(), &[a]);

    // Plain click clears multi-selection.
    click_row(&mut f.roster, b, true);
    assert_eq!(f.roster.multi_selected(), &[a, b]);
    click_row(&mut f.roster, a, false);
    assert!(f.roster.multi_selected().is_empty());
    f.roster.mouse_up();

    // Pressing Start room on the selection bar opens RoomForm pre-filled with
    // the selected bots and the first selected bot as lead.
    click_row(&mut f.roster, a, true);
    click_row(&mut f.roster, b, true);
    assert!(f.roster.press_key(MULTI_BAR_ROOM));
    let form = f.roster.room_form().expect("room form opened");
    assert_eq!(form.selected_bots(), &[a, b]);
    assert_eq!(form.lead_bot(), Some(a));
    assert!(f.roster.multi_selected().is_empty());
}

#[test]
fn multi_select_bulk_routines_scans_counts_and_dispatches_toggle() {
    use super::super::link::BotRoutineCounts;
    let mut f = fixture();
    let alpha = f.bot("Alpha");
    let beta = f.bot("Beta");
    let (a, b) = (alpha.id, beta.id);
    f.shown_with(vec![alpha, beta]);
    let _ = f.activity_asked();

    assert!(f.roster.toggle_multi_selected(a));
    assert!(f.roster.toggle_multi_selected(b));

    let scan_seq = match f.commands.try_recv().expect("ReadBulkRoutines sent") {
        Command::ReadBulkRoutines { seq, bots } => {
            assert_eq!(bots, vec![a, b]);
            seq
        }
        _ => panic!("expected ReadBulkRoutines"),
    };
    f.answers
        .send(Answer::BulkRoutines {
            seq: scan_seq,
            result: Ok(vec![
                (
                    a,
                    BotRoutineCounts {
                        active: 1,
                        paused: 2,
                    },
                ),
                (
                    b,
                    BotRoutineCounts {
                        active: 2,
                        paused: 0,
                    },
                ),
            ]),
        })
        .unwrap();
    assert!(f.roster.maintain());
    assert_eq!(
        f.roster.multi_routine_counts(&[a, b]),
        Some(BotRoutineCounts {
            active: 3,
            paused: 2
        })
    );

    assert!(f.roster.set_selected_routines_enabled(&[a, b], false));
    assert!(f.roster.multi_routines_toggling());
    let toggle_seq = match f.commands.try_recv().expect("SetBotsRoutinesEnabled sent") {
        Command::SetBotsRoutinesEnabled { seq, bots, enabled } => {
            assert_eq!(bots, vec![a, b]);
            assert!(!enabled);
            seq
        }
        _ => panic!("expected SetBotsRoutinesEnabled"),
    };
    f.answers
        .send(Answer::BotsRoutinesToggled {
            seq: toggle_seq,
            bots: vec![a, b],
            enabled: false,
            updated: 3,
            failed: 0,
            counts: vec![
                (
                    a,
                    BotRoutineCounts {
                        active: 0,
                        paused: 3,
                    },
                ),
                (
                    b,
                    BotRoutineCounts {
                        active: 0,
                        paused: 2,
                    },
                ),
            ],
        })
        .unwrap();
    assert!(f.roster.maintain());
    assert!(!f.roster.multi_routines_toggling());
    assert_eq!(
        f.roster.take_bulk_routine_result(),
        Some(BulkRoutineResult {
            bots: vec![a, b],
            enabled: false,
            updated: 3,
            failed: 0,
        })
    );
    assert_eq!(
        f.roster.multi_routine_counts(&[a, b]),
        Some(BotRoutineCounts {
            active: 0,
            paused: 5
        })
    );
}

#[test]
fn compact_bots_header_cloud_button_and_quiet_live_statuses() {
    let _theme = crate::tests::lock_theme();
    let home = WorkspaceId::new();
    let mut roster = BotsRoster::default();
    let idle = bot(BotId::mint(), home, "IdleBot", false);
    let working = bot(BotId::mint(), home, "WorkBot", false);
    let queued = bot(BotId::mint(), home, "QueueBot", false);
    let paused = bot(BotId::mint(), home, "PausedBot", true);
    roster.inbox_fixture(
        home,
        vec![],
        vec![],
        vec![
            idle.clone(),
            working.clone(),
            queued.clone(),
            paused.clone(),
        ],
        0,
    );

    // Cloud Pods icon-chip is hidden from the sidebar while SHOW_CLOUD_PODS_BUTTON is off;
    // Cloud Pods remains reachable from the `…` menu and the roster keeps indicator state cleanly.
    for (tone, tip) in [
        (CloudPodsTone::Empty, "No Cloud Pods · Click to add a Pod"),
        (CloudPodsTone::Ready, "1 Pod online · 4 bots hosted"),
        (CloudPodsTone::Working, "1 Pod online · 1 active"),
        (CloudPodsTone::Queued, "1 Pod online · 1 queued"),
        (
            CloudPodsTone::Warning,
            "Pod A · Not enough capacity at 9:00 AM",
        ),
    ] {
        roster.set_cloud_pods_indicator(CloudPodsIndicator {
            pod_count: usize::from(tone != CloudPodsTone::Empty),
            tone,
            tooltip: tip.into(),
        });
        roster.with_input_frame(area(), top(), |_, frame| {
            assert!(frame.node(inbox::CLOUD_PODS).is_none());
        });
        let mut scene = Scene::new();
        crate::input_engine::with(|engine| {
            roster.draw(&mut scene, Affine::IDENTITY, engine, area(), top());
        });
    }
    assert!(!roster.keyboard_stops().contains(&inbox::CLOUD_PODS));
    assert!(!roster.press_key(inbox::CLOUD_PODS));
    assert!(!roster.take_cloud_pods());

    // Quiet human statuses for hosted bots (`Pod A`, `Pod A · Working`, `Pod A · Queued (#2)`, `Pod A · Paused`).
    roster.set_bot_cloud_statuses(
        [
            (
                idle.id,
                BotCloudStatus {
                    pod_name: "Pod A".into(),
                    queued: None,
                },
            ),
            (
                working.id,
                BotCloudStatus {
                    pod_name: "Pod A".into(),
                    queued: None,
                },
            ),
            (
                queued.id,
                BotCloudStatus {
                    pod_name: "Pod A".into(),
                    queued: Some(2),
                },
            ),
            (
                paused.id,
                BotCloudStatus {
                    pod_name: "Pod A".into(),
                    queued: None,
                },
            ),
        ]
        .into(),
    );
    roster.activity_read_for_test(
        vec![BotActivity {
            bot_id: working.id,
            chat_id: working.main_chat,
            state: BotActivityState::Running,
        }],
        false,
        std::time::Instant::now(),
    );
    assert_eq!(
        roster.bot_row_preview(roster.row(idle.id).unwrap()),
        "Pod A"
    );
    assert_eq!(
        roster.bot_row_preview(roster.row(working.id).unwrap()),
        "Pod A · Working"
    );
    assert_eq!(
        roster.bot_row_preview(roster.row(queued.id).unwrap()),
        "Pod A · Queued (#2)"
    );
    assert_eq!(
        roster.bot_row_preview(roster.row(paused.id).unwrap()),
        "Pod A · Paused"
    );
    roster.with_input_frame(area(), top(), |_, frame| {
        assert_eq!(
            frame
                .nodes
                .iter()
                .filter(|n| n.name == "Bot last message")
                .count(),
            4
        );
    });
}

#[test]
fn pod_routines_request_waits_for_live_link_merges_partial_rows_and_retries_after_errors() {
    use crate::bots::link::PodRoutineRecord;
    use koru_delegate_core::ScheduleId;
    use koru_recurrence::RecurrenceRule;
    use std::time::{Duration, Instant};

    let bot_a = BotId::mint();
    let bot_b = BotId::mint();
    let mut roster = BotsRoster::default();

    // Bug A regression: calling request_pod_routines before `link` exists must NOT
    // permanently lock `for_bots` to `[bot_a, bot_b]` at 0 routines.
    roster.request_pod_routines(&[bot_a, bot_b]);
    assert!(roster.pod_routines_needs_request(&[bot_a, bot_b], Instant::now()));
    assert!(!roster.pod_routines_loading());

    // Once a link is attached, the request goes out and loads.
    let (link, commands, answers) = BotsLink::test_pair();
    roster.link = Some(link);
    roster.request_pod_routines(&[bot_a, bot_b]);
    assert!(roster.pod_routines_loading());
    assert!(!roster.pod_routines_needs_request(&[bot_a, bot_b], Instant::now()));
    let (seq, requested) = match commands.try_recv().unwrap() {
        Command::ReadPodRoutines { seq, bots } => (seq, bots),
        _ => panic!("expected ReadPodRoutines command"),
    };
    assert_eq!(requested.len(), 2);

    // Partial answer (`had_errors: true`) keeps bot_a's routines and schedules a retry.
    let rule = RecurrenceRule::zoned("0 9 * * *".parse().unwrap(), "UTC").unwrap();
    answers
        .send(Answer::PodRoutines {
            seq,
            rows: vec![(
                bot_a,
                vec![PodRoutineRecord {
                    schedule_id: ScheduleId::mint(),
                    name: "Morning digest".into(),
                    recurrence: rule,
                }],
            )],
            had_errors: true,
        })
        .unwrap();
    assert!(roster.maintain());
    assert!(!roster.pod_routines_loading());
    assert_eq!(roster.pod_routines_map().get(&bot_a).map(Vec::len), Some(1));
    assert!(roster.pod_routines.retry_at.is_some());
    assert!(!roster.pod_routines_needs_request(&[bot_a, bot_b], Instant::now()));
    assert!(
        roster
            .pod_routines_needs_request(&[bot_a, bot_b], Instant::now() + Duration::from_secs(11))
    );

    // When the retry timer expires, request_pod_routines re-sends and clears retry_at on success.
    roster.pod_routines.retry_at = Some(Instant::now() - Duration::from_secs(1));
    roster.request_pod_routines(&[bot_a, bot_b]);
    let seq2 = match commands.try_recv().unwrap() {
        Command::ReadPodRoutines { seq, .. } => seq,
        _ => panic!("expected retry ReadPodRoutines command"),
    };
    assert_ne!(seq2, seq);
    answers
        .send(Answer::PodRoutines {
            seq: seq2,
            rows: vec![(bot_b, vec![])],
            had_errors: false,
        })
        .unwrap();
    assert!(roster.maintain());
    assert!(roster.pod_routines.retry_at.is_none());
    // bot_a's routines remain preserved when bot_b answers cleanly!
    assert_eq!(roster.pod_routines_map().get(&bot_a).map(Vec::len), Some(1));
}
