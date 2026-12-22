// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::bots::{link::Listing, tests::bot};
use koru_ai_core::{WorkspaceId, bots::BotActivityPage};
use koru_workspace_host::View;
use routine::{Command as R, Response as RR};
use thread::{Command as T, Response as TR};
use vello::{Scene, kurbo::Affine};
use worker::Service;

mod directory_cases;
mod history_cases;
mod pod_clear;

fn uuid(n: u128) -> Uuid {
    Uuid::from_u128(n)
}
fn scope() -> Scope {
    Scope {
        owner: 1,
        profile: uuid(1000),
        workspace: WorkspaceId::from_uuid(uuid(1001)),
    }
}
fn stamp(n: u64) -> Stamp {
    Stamp {
        membership: None,
        engine_boot: uuid(1002),
        assign_summary_rev: n,
    }
}

fn result(n: u128) -> Opened {
    let a = Address {
        order: Order {
            level: Level::Normal,
            to_read: true,
            at_ms: 123,
            id: CardId::Result(uuid(n)),
        },
        thread: uuid(7000 + n),
        bot: Some(uuid(2)),
        room: false,
        routine: Some(uuid(35)),
        result_sequence: Some(n as u64),
    };
    let item = routine::ReviewItem {
        occurrence: uuid(n),
        routine: uuid(35),
        name: "Reply scout".into(),
        card: uuid(8000 + n),
        reply: uuid(9000 + n),
        published_at_ms: 123,
        review: Some("pending".into()),
        preview: "An update".into(),
        truncated: false,
        revision: 7,
        shown_card: None,
        question: None,
        failed_start: None,
        assignment_origin: None,
        room_hop_pause: None,
    };
    Opened {
        card: Card { address: a, item },
        text: "The full result".into(),
        run: None,
        settled: false,
    }
}

fn rows(n: u64) -> Rows {
    let count = Count {
        to_answer: 0,
        to_read: n,
    };
    let b = Some(uuid(2));
    let mut page = Rows {
        stamp: stamp(1),
        total: count,
        groups: vec![],
        listed: vec![],
        routines: vec![],
        rows: vec![],
        next: None,
    };
    if n > 0 {
        page.groups.push(Group {
            bot: b,
            count,
            through_sequence: Some(n),
            cards_digest: String::new(),
            replies_digest: String::new(),
        });
        page.listed.push(Listed {
            bot: b,
            room: None,
            count,
        });
        page.routines.push(RoutineCount {
            bot: b.unwrap(),
            deleted: false,
            through_sequence: Some(n),
            share: RoutineShare {
                routine: uuid(35),
                name: "Reply scout".into(),
                revision: 7,
                enabled: true,
                results: n,
                questions: 0,
                newest_ms: 123,
                next_due_ms: None,
            },
        });
        page.rows.push(Row {
            first: result(1).card.address,
            title: "Reply scout".into(),
            preview: "".into(),
            count: n,
        });
    }
    page
}
fn view(n: u64) -> QueueView {
    let scope = scope();
    let mut v = QueueView::new(scope, Default::default(), Default::default());
    let mut other = bot(BotId::from_uuid(uuid(2)), scope.workspace, "Growth", false);
    other.main_chat = ChatId::from_uuid(uuid(820));
    let snapshot = Snapshot {
        progress: None,
        archived_rooms: vec![],
        room_replies: vec![],
        rooms: vec![],
        features: Default::default(),
        bots: vec![
            bot(BotId::from_uuid(uuid(1)), scope.workspace, "Other", false),
            other,
        ],
        activity: BotActivityPage {
            rooms: vec![],
            entries: vec![],
            next_cursor: None,
            truncated: false,
        },
        creations: Listing::all(vec![]),
        waiting: Some(rows(n)),
    };
    let page = rows(n);
    v.chips = chips(&page, None, &snapshot);
    v.snapshot = Some(Arc::new(snapshot));
    v.catalog = page.routines.clone();
    v.rows = Some(page);
    v.set_viewport(640., 720.);
    v
}

fn render(v: &mut QueueView, l: Lang) {
    v.paint(&mut Scene::new(), Affine::IDENTITY, l);
    let f = v.frame.as_ref().unwrap();
    assert!(f.diagnostics.is_empty(), "{:?}", f.diagnostics);
    let mut ids = HashSet::new();
    for (id, _, rect, _) in v.controls() {
        assert!(ids.insert(id));
        assert!(
            rect.w > 0. && rect.x >= 0. && rect.x + rect.w <= v.viewport.0 + 0.1,
            "{rect:?}"
        );
    }
}

#[test]
fn queue_layout_uses_one_frame_for_row_and_card_in_each_locale() {
    let _theme = crate::tests::lock_theme();
    let mut v = view(6);
    v.rows.as_mut().unwrap().rows[0].title = "عنوان طويل جدًا".repeat(50);
    for l in Lang::ALL {
        for w in [355., 720.] {
            v.set_viewport(w, 720.);
            render(&mut v, l);
            let row = v
                .frame
                .as_ref()
                .unwrap()
                .node(v.key_for(Action::View(result(1).id())))
                .unwrap();
            assert_eq!(
                v.frame
                    .as_ref()
                    .unwrap()
                    .hit_at(row.rect.x + 2., row.rect.y + 2.),
                row.key
            );
        }
    }
    v.select(result(1));
    for l in Lang::ALL {
        render(&mut v, l);
    }
    let stale = v
        .controls()
        .into_iter()
        .find(|(_, s, _, _)| s == t(Lang::Ja, Key::BotsReviewOk))
        .unwrap()
        .0;
    v.select(result(2));
    render(&mut v, Lang::Ja);
    assert!(!v.accessible_action(stale, accesskit::Action::Click));
    assert_eq!(v.id(), Some(result(2).id()));
}

// A deterministic in-memory port. The engine separately tests the real SQL,
// its ordering and its durable reply receipt. This fixture varies the order
// and page cuts while the real tab is waiting for an answer.
struct Pages {
    items: Vec<Opened>,
    version: Stamp,
    next_version: Option<Stamp>,
    row_reads: std::cell::Cell<usize>,
}
impl Pages {
    fn new(items: Vec<Opened>) -> Self {
        Self {
            items,
            version: stamp(1),
            next_version: None,
            row_reads: Default::default(),
        }
    }
    fn selection(&self, filter: Option<Filter>) -> Vec<&Opened> {
        self.items
            .iter()
            .filter(|o| {
                let a = o.card.address;
                match filter {
                    Some(Filter::ListedBot(id)) => a.bot == Some(id) && !a.room,
                    Some(Filter::Bot(id)) => a.bot == Some(id),
                    Some(Filter::Routine(id)) => a.routine == Some(id),
                    Some(Filter::Chats(id)) => a.bot == Some(id) && a.routine.is_none(),
                    Some(Filter::Room(id)) => a.room && a.thread == id,
                    None => true,
                }
            })
            .collect()
    }
    fn page(&self, filter: Option<Filter>, after: Option<Cursor>) -> Rows {
        let items = self.selection(filter);
        let mut page = rows(items.len() as u64);
        // Keep the totals returned by fresh reads on the same Bot as its cards.
        if let Some(bot) = items.first().and_then(|o| o.card.address.bot) {
            page.groups[0].bot = Some(bot);
            page.listed[0].bot = Some(bot);
            page.routines[0].bot = bot;
        }
        page.stamp = if after.is_some() {
            self.next_version.unwrap_or(self.version)
        } else {
            self.version
        };
        let pending: Vec<_> = items
            .iter()
            .filter(|o| after.is_none_or(|c| o.card.address.order > c.after))
            .collect();
        page.rows = pending
            .iter()
            .take(200)
            .map(|o| Row {
                first: o.card.address,
                title: o.card.item.name.clone(),
                preview: String::new(),
                count: 1,
            })
            .collect();
        if pending.len() > 200 {
            page.next = Some(Cursor {
                stamp: page.stamp,
                after: page.rows.last().unwrap().first.order,
            });
        }
        page.total.to_read = items
            .iter()
            .filter(|o| o.card.address.order.to_read)
            .count() as u64;
        page.total.to_answer = items.len() as u64 - page.total.to_read;
        page
    }
    fn publish(&self, v: &mut QueueView) {
        let baseline = view(1);
        let s = v.snapshot.as_ref().or(baseline.snapshot.as_ref()).unwrap();
        v.snapshot = Some(Arc::new(Snapshot {
            progress: None,
            archived_rooms: vec![],
            room_replies: vec![],
            rooms: vec![],
            features: Default::default(),
            bots: s.bots.clone(),
            activity: s.activity.clone(),
            creations: Listing::all(vec![]),
            waiting: Some(self.page(None, None)),
        }));
        v.invalidate_read();
    }
    fn drive(&self, v: &mut QueueView) {
        for _ in 0..4 {
            let r = v.request().unwrap();
            v.dirty = false;
            v.reading = true;
            let answer = r.run(self);
            v.receive(Reply::List(r.scope, r.epoch, self.version, answer));
            if !v.dirty {
                return;
            }
        }
        panic!("pass did not terminate")
    }
}
impl Service for Pages {
    fn routine(&self, c: &R) -> Result<RR, Fault> {
        match c {
            R::Waiting(q) => {
                self.row_reads.set(self.row_reads.get() + 1);
                Ok(RR::Waiting {
                    page: self.page(q.filter, q.cursor),
                })
            }
            R::WaitingCards(q) => {
                let items = self.selection(q.filter);
                let exact = q
                    .start
                    .and_then(|id| items.iter().position(|o| o.id() == id));
                let start = exact.unwrap_or_else(|| {
                    q.cursor.map_or(0, |c| {
                        items.partition_point(|o| o.card.address.order <= c.after)
                    })
                });
                let cards: Vec<_> = items
                    .iter()
                    .skip(start)
                    .take(16)
                    .map(|o| o.card.clone())
                    .collect();
                let next = (start + cards.len() < items.len()).then(|| Cursor {
                    stamp: self.version,
                    after: cards.last().unwrap().address.order,
                });
                Ok(RR::WaitingCards {
                    page: Cards {
                        stamp: self.version,
                        cards,
                        next,
                        gone: q.start.is_some() && exact.is_none(),
                    },
                })
            }
            R::Review {
                bot,
                occurrence,
                offset,
            } => {
                let o = self
                    .items
                    .iter()
                    .find(|o| o.id() == CardId::Result(*occurrence))
                    .unwrap();
                Ok(RR::Review {
                    detail: routine::ReviewDetail {
                        bot: bot.as_uuid(),
                        item: o.card.item.clone(),
                        text: o.text.clone(),
                        offset: *offset,
                        next: None,
                        replied: None,
                        run: None,
                    },
                })
            }
            _ => panic!("a list read wrote to the service"),
        }
    }
    fn thread(&self, _: &T) -> Result<TR, Fault> {
        panic!("a list read sent a message")
    }
}
fn question(n: u128, approval: bool) -> Opened {
    let mut o = result(n);
    o.card.address.order.id = CardId::Question(uuid(n));
    o.card.address.order.to_read = false;
    o.card.address.routine = None;
    o.card.address.result_sequence = None;
    let prompt = if approval {
        thread::Prompt::Approval {
            summary: "Permit?".into(),
            choices: vec![],
            detail: Some("Run".into()),
        }
    } else {
        thread::Prompt::Questions {
            questions: vec![koru_session_protocol::AgentQuestion {
                id: "q".into(),
                header: "".into(),
                question: "Which?".into(),
                options: vec![],
                allow_other: true,
                secret: false,
            }],
            blocking: true,
            delivery: Default::default(),
        }
    };
    o.card.item.question = Some(routine::WaitingQuestion {
        id: uuid(n),
        thread: ChatId::from_uuid(o.card.address.thread),
        prompt,
        provider_available: true,
        peer: approval.then(|| "Other".into()),
        thread_kind: Some("between_bots".into()),
    });
    o
}

#[test]
fn long_list_and_seventeenth_question_keep_the_open_card_across_page_motion() {
    let mut pages = Pages::new((1..=201).map(|i| question(i, false)).collect());
    let mut v = view(201);
    pages.publish(&mut v);
    pages.drive(&mut v);
    assert_eq!(v.rows.as_ref().unwrap().rows.len(), 200);
    assert!(v.more);
    v.activate(Action::MoreRows);
    let delayed = v.request().unwrap();
    let old = delayed.run(&pages).unwrap();
    pages.next_version = Some(stamp(2));
    assert!(matches!(delayed.run(&pages), Err(Fault::Stale)));
    pages.next_version = None;
    pages.drive(&mut v);
    assert_eq!(v.rows.as_ref().unwrap().rows.len(), 201);
    v.activate(Action::View(question(150, false).id()));
    pages.drive(&mut v);
    assert_eq!(v.id(), Some(question(150, false).id()));
    pages.items.insert(0, question(0, false));
    pages.version = stamp(2);
    pages.publish(&mut v);
    pages.drive(&mut v);
    v.receive(Reply::List(v.scope, delayed.epoch, stamp(1), Ok(old)));
    assert_eq!(v.id(), Some(question(150, false).id()));
    let listed = &v.rows.as_ref().unwrap().rows;
    assert_eq!(listed.len(), 202);
    assert_eq!(
        listed
            .iter()
            .map(|r| r.first.order.id)
            .collect::<HashSet<_>>()
            .len(),
        202
    );
    assert_eq!(listed[0].first.order.id, question(0, false).id());
    v.activate(Action::Next);
    pages.drive(&mut v);
    assert_eq!(v.id(), Some(question(0, false).id()));
    let mut seventeen = Pages::new((1..=17).map(|i| question(i, false)).collect());
    v.back();
    seventeen.publish(&mut v);
    v.activate(Action::Start);
    let mut shown = HashSet::new();
    for i in 1..=17 {
        seventeen.drive(&mut v);
        assert_eq!(v.id(), Some(CardId::Question(uuid(i))));
        assert!(shown.insert(v.id().unwrap()));
        v.activate(Action::Next);
    }
    let before = seventeen.row_reads.get();
    seventeen.drive(&mut v);
    assert!(seventeen.row_reads.get() > before);
    assert!(v.ended && v.current.is_none() && v.seek.is_none());
    assert_eq!(total(v.rows.as_ref().unwrap().total), 17);
    seventeen.items.clear();
    seventeen.version = stamp(3);
    seventeen.publish(&mut v);
    seventeen.drive(&mut v);
    assert_eq!(total(v.rows.unwrap().total), 0);
}

#[test]
fn clear_all_advances_from_the_cleared_card_or_returns_to_all_bots() {
    let _theme = crate::tests::lock_theme();
    for other in [true, false] {
        let mut v = view(2);
        let cleared = Filter::ListedBot(uuid(2));
        v.filter = Some(cleared);
        v.select(result(1));
        let clear = Clear::all(v.snapshot.as_ref().unwrap(), uuid(2)).unwrap();
        let pending = clear.request(v.opening, v.scope, false);
        v.pending = Some(pending.clone());
        let mut next = result(3);
        next.card.address.bot = Some(uuid(1));
        let pages = Pages::new(if other { vec![next] } else { vec![] });
        pages.publish(&mut v);
        if other {
            // The hub can already have seen the removal before the reply.
            pages.drive(&mut v);
            assert!(v.current.as_ref().unwrap().settled);
            render(&mut v, Lang::En);
            assert!(
                !v.controls
                    .iter()
                    .any(|(_, action)| *action == Action::Filter(Some(cleared)))
            );
        }
        v.receive(Reply::Receipt(v.scope, pending, Ok(())));
        assert!(v.current.is_none() && v.seek.is_some());
        pages.drive(&mut v);
        render(&mut v, Lang::En);
        assert!(
            !v.controls
                .iter()
                .any(|(_, action)| *action == Action::Filter(Some(cleared)))
        );
        if other {
            assert_eq!(v.id(), Some(result(3).id()));
            assert_eq!(v.filter, Some(Filter::ListedBot(uuid(1))));
            assert!(!v.current.as_ref().unwrap().settled);
            v.activate(Action::Back);
        }
        assert!(v.at_inbox_root());
    }
}

#[test]
fn clear_leaves_unrelated_questions_and_new_results_in_the_pass() {
    let _theme = crate::tests::lock_theme();
    for keep_question in [true, false] {
        let mut v = view(1);
        v.filter = Some(Filter::ListedBot(uuid(2)));
        let first = if keep_question {
            question(1, true)
        } else {
            result(1)
        };
        let current = first.id();
        v.select(first);
        let clear = Clear::all(v.snapshot.as_ref().unwrap(), uuid(2)).unwrap();
        let pending = clear.request(v.opening, v.scope, false);
        v.pending = Some(pending.clone());
        v.receive(Reply::Receipt(v.scope, pending, Ok(())));
        if keep_question {
            assert_eq!(v.id(), Some(current));
            assert!(!v.current.as_ref().unwrap().settled);
            assert!(v.seek.is_none());
        } else {
            let pages = Pages::new(vec![result(2)]);
            pages.publish(&mut v);
            pages.drive(&mut v);
            assert_eq!(v.id(), Some(result(2).id()));
            assert_eq!(v.filter, Some(Filter::ListedBot(uuid(2))));
        }
    }
}

#[test]
fn remember_clear_applies_only_after_confirm_and_never_to_pause() {
    let mut view = view(7);
    let profile = Uuid::new_v4();
    view.scope.profile = profile;
    let clear = Clear {
        bot: uuid(2),
        routine: Some(uuid(35)),
        count: 7,
        boundary: Boundary::Sequence(7),
        pause: None,
    };
    let (tx, writes) = std::sync::mpsc::sync_channel(2);
    let (_keep, rx) = std::sync::mpsc::channel();
    view.worker = Some(Worker { tx, rx });

    assert!(view.activate(Action::Clear(clear)));
    assert!(view.activate(Action::RememberClear));
    assert!(view.activate(Action::Cancel));
    assert!(!koru_ai_ui::skips_result_clear_confirmation(profile));
    assert!(writes.try_recv().is_err());

    assert!(view.activate(Action::Clear(clear)));
    assert!(!view.remember_clear);
    assert!(view.activate(Action::RememberClear));
    assert!(view.activate(Action::Confirm));
    let Job::Write(scope, pending) = writes.try_recv().unwrap() else {
        panic!()
    };
    assert!(koru_ai_ui::skips_result_clear_confirmation(profile));
    view.receive(Reply::Receipt(scope, pending, Ok(())));

    let pause = Clear {
        pause: Some(7),
        ..clear
    };
    assert!(view.activate(Action::Clear(pause)));
    assert!(matches!(view.menu, Some(Menu::Confirm(candidate)) if candidate == pause));
    assert!(!view.activate(Action::RememberClear));
    assert!(writes.try_recv().is_err());
    assert!(view.activate(Action::Cancel));

    assert!(view.activate(Action::Clear(clear)));
    let Job::Write(_, pending) = writes.try_recv().unwrap() else {
        panic!()
    };
    assert!(
        matches!(pending.command, Write::Clear { clear: candidate, pause: None, .. } if candidate == clear)
    );
    assert!(view.menu.is_none());
    assert!(!koru_ai_ui::skips_result_clear_confirmation(Uuid::new_v4()));

    let request = Open::pill(
        clear.bot,
        koru_ai_ui::QueueRequest::Clear {
            count: 7,
            through: 7,
        },
    );
    let mut from_chat = QueueView::new(view.scope, Default::default(), request);
    assert_eq!(from_chat.direct_clear, request.clear);
    assert!(from_chat.menu.is_none());
    from_chat.visibility(None, false);
    assert!(from_chat.direct_clear.is_none());
}

#[test]
fn clear_prompt_names_the_count_and_the_routine_for_one_or_many_results() {
    let _theme = crate::tests::lock_theme();
    for (count, opening) in [
        (1, "Clear 1 result? Only this result from Reply scout"),
        (5, "Clear 5 results? Only these 5 results from Reply scout"),
    ] {
        let mut view = view(count);
        let clear = Clear {
            bot: uuid(2),
            routine: Some(uuid(35)),
            count,
            boundary: Boundary::Sequence(count),
            pause: None,
        };
        assert!(view.activate(Action::Clear(clear)));
        render(&mut view, Lang::En);
        let node = view.frame.as_ref().unwrap().node(elements::LIST).unwrap();
        assert!(
            matches!(&node.label, Some(koru_draw::el::Name::Text(s)) if s.starts_with(opening)),
            "expected {opening:?}, got {:?}",
            node.label
        );
    }
}

#[test]
fn clear_uses_the_shared_prompt_and_only_its_buttons_answer() {
    use koru_draw::{inspect, scene};
    use winit::keyboard::{Key as Input, ModifiersState, NamedKey};
    let _theme = crate::tests::lock_theme();
    let mut doc =
        koru_core::schema::WorkspaceDoc::create(koru_core::WorkspaceId::new(), "Inbox").unwrap();
    for pause in [None, Some(7)] {
        let mut v = view(79);
        let clear = Clear {
            bot: uuid(2),
            routine: Some(uuid(35)),
            count: 79,
            boundary: Boundary::Sequence(79),
            pause,
        };
        assert!(v.activate(Action::Clear(clear)));
        assert_eq!(v.focus, Some(Action::Cancel));
        for lang in Lang::ALL {
            v.set_viewport(355., 520.);
            let capture =
                inspect::Frame::begin(1, Affine::IDENTITY, scene::rect(0., 0., 355., 520.));
            render(&mut v, lang);
            let snapshot = capture.finish();
            assert!(snapshot.records.iter().any(|r| r.name == "KoruModal"));
            let start = snapshot
                .records
                .iter()
                .position(|r| r.name == "KoruPrompt")
                .unwrap();
            // KoruModal is hoisted ahead of the Inbox in the inspector.
            // Only compare buttons owned by this prompt.
            let drawn: Vec<_> = snapshot
                .records
                .iter()
                .filter(|r| {
                    r.name == "KoruButton"
                        && std::iter::successors(r.parent, |i| snapshot.records[*i].parent)
                            .any(|i| i == start)
                })
                .map(|r| r.rect())
                .collect();
            assert_eq!(drawn.len(), 2);
            assert_eq!(v.controls.len(), if pause.is_some() { 2 } else { 3 });
            for (rect, a) in drawn.iter().zip([Action::Confirm, Action::Cancel]) {
                let target = v.frame.as_ref().unwrap().node(v.key_for(a)).unwrap().rect;
                assert!(
                    (rect.x0 - target.x as f64).abs() < 0.1
                        && (rect.y0 - target.y as f64).abs() < 0.1,
                    "{rect:?} {target:?}"
                );
                assert!(
                    (rect.width() - target.w as f64).abs() < 0.1
                        && (rect.height() - target.h as f64).abs() < 0.1
                );
            }
        }
        assert!(v.key(
            &mut doc,
            &Input::Named(NamedKey::Enter),
            None,
            ModifiersState::empty()
        ));
        assert!(v.menu.is_none() && v.pending.is_none());
    }
}

#[test]
fn header_and_pill_have_the_same_pass_and_every_menu_freezes_its_clear() {
    let _theme = crate::tests::lock_theme();
    let pages = Pages::new(vec![result(1), result(2), result(3)]);
    for source in 0..3 {
        let mut v = view(3);
        match source {
            0 => {
                v.root = Some(uuid(2));
                v.activate(Action::Filter(Some(Filter::Routine(uuid(35)))));
                pages.drive(&mut v);
                v.activate(Action::View(result(1).id()));
            }
            1 => {
                v.select(result(3));
                v.activate(Action::Menu(uuid(2)));
                render(&mut v, Lang::En);
                assert!(
                    v.controls
                        .iter()
                        .any(|(_, a)| matches!(a,Action::Clear(c) if c.count==3 && c.boundary==Boundary::Sequence(3)))
                );
                v.activate(Action::Filter(Some(Filter::Routine(uuid(35)))));
            }
            _ => v.open(
                v.scope,
                Open {
                    bot: Some(uuid(2)),
                    filter: Some(Filter::Routine(uuid(35))),
                    direct: true,
                    ..Default::default()
                },
            ),
        }
        pages.publish(&mut v);
        for i in 1..=3 {
            pages.drive(&mut v);
            assert_eq!(v.id(), Some(result(i).id()));
            v.activate(Action::Next);
        }
        pages.drive(&mut v);
        assert!(v.ended && v.current.is_none());
        assert_eq!(total(v.rows.as_ref().unwrap().total), 3);
    }
    let mut v = view(2);
    v.activate(Action::More(result(1).id()));
    v.catalog = rows(3).routines;
    render(&mut v, Lang::En);
    let clear = v
        .controls
        .iter()
        .find_map(|(_, a)| match a {
            Action::Clear(c) if c.pause.is_some() => Some(*c),
            _ => None,
        })
        .unwrap();
    assert_eq!(clear.count, 2);
    assert_eq!(clear.boundary, Boundary::Sequence(2));
    assert_eq!(clear.pause, Some(7));
    v.activate(Action::Cancel);
    v.catalog[0].deleted = true;
    v.activate(Action::More(result(1).id()));
    render(&mut v, Lang::En);
    assert!(
        !v.controls
            .iter()
            .any(|(_, a)| matches!(a, Action::Edit(_) | Action::Metrics(_))
                || matches!(a,Action::Clear(c) if c.pause.is_some()))
    );
}

// A deliberately acknowledged first phase and a lost second phase. The
// fake service stores requests exactly once, keyed by the real command id.
#[derive(Default)]
struct Receipts {
    sends: RefCell<HashSet<Uuid>>,
    first: std::cell::Cell<usize>,
    done: RefCell<HashSet<Uuid>>,
    cleared: std::cell::Cell<bool>,
}
impl Service for Receipts {
    fn routine(&self, c: &R) -> Result<RR, Fault> {
        match c {
            R::SaveReview {
                id,
                from_card: true,
                occurrence,
                document,
                title,
                ..
            } => {
                assert_eq!(*occurrence, uuid(1));
                self.first.set(self.first.get() + 1);
                Ok(RR::SavedReview {
                    request: *id,
                    document: *document,
                    title: title.clone(),
                    workspace: scope().workspace.as_uuid(),
                })
            }
            R::RunNow {
                id,
                routine,
                revision,
                ..
            } => {
                assert_eq!((*routine, *revision), (uuid(35), 7));
                self.first.set(self.first.get() + 1);
                Ok(RR::Started {
                    request: *id,
                    replayed: false,
                    occurrence: routine::Occurrence {
                        id: uuid(19),
                        routine: *routine,
                        definition_revision: *revision,
                        occurrence_ms: 50,
                        manual: true,
                        state: "running".into(),
                        reason: None,
                        message: None,
                        reply: None,
                        card: None,
                        recorded_at_ms: 50,
                        updated_at_ms: 50,
                        preview: None,
                        review: None,
                        run: None,
                    },
                })
            }
            R::SkipReview {
                id,
                occurrence,
                done: true,
                ..
            } => {
                let mut item = result(occurrence.as_u128()).card.item;
                if self.cleared.get() {
                    item.review = Some("skipped".into());
                } else if self.done.borrow_mut().insert(*id) {
                    return Err(Fault::Problem(Problem::Offline));
                } else {
                    item.review = Some("handled".into());
                }
                Ok(RR::SkippedReview {
                    request: *id,
                    item,
                    replayed: true,
                })
            }
            _ => panic!("unexpected routine operation"),
        }
    }
    fn thread(&self, c: &T) -> Result<TR, Fault> {
        let T::Send {
            id,
            thread,
            bot,
            body,
            from_card: Some(source),
            in_reply_to,
            ..
        } = c
        else {
            panic!("expected a card reply")
        };
        assert_eq!(bot.as_uuid(), uuid(2));
        assert_eq!(thread.as_uuid(), uuid(820));
        assert_eq!(body, "original reply");
        assert_eq!(source.workspace, scope().workspace);
        assert_eq!(source.occurrence, uuid(1));
        assert_eq!(*in_reply_to, Some(uuid(8001)));
        if self.cleared.get() {
            return Err(Fault::Already);
        }
        if self.sends.borrow_mut().insert(*id) {
            return Err(Fault::Problem(Problem::Offline));
        }
        Ok(TR::Accepted {
            request: *id,
            message: uuid(83),
            thread: thread.as_uuid(),
            sequence: 1,
            replayed: true,
        })
    }
}

fn type_answer(v: &mut QueueView, s: &str) {
    v.inputs[0].borrow_mut().set_text(&mut v.engine, s);
    v.input_changed(0);
}

impl QueueView {
    pub(super) fn answer_attached_fixture(
        &mut self,
        snapshot: Arc<Snapshot>,
        settle: impl FnOnce(CardId),
    ) {
        let (chat, CardId::Question(id)) = self.attached.unwrap() else {
            panic!("expected the page question")
        };
        let waiting = snapshot.waiting.as_ref().unwrap();
        let mut item = question(id.as_u128(), false);
        item.card.address = waiting
            .rows
            .iter()
            .map(|r| r.first)
            .find(|a| a.order.id == item.id())
            .unwrap();
        assert_eq!(item.card.address.thread, chat);
        item.card.item.question.as_mut().unwrap().thread = ChatId::from_uuid(chat);
        let mut pages = Pages::new(vec![item]);
        pages.version = waiting.stamp;
        self.snapshot = Some(snapshot);
        pages.drive(self);
        type_answer(self, "Wednesday");
        let pending = self.request_action(Action::Reply).unwrap();
        assert_eq!(pending.card, Some(CardId::Question(id)));
        self.pending = Some(pending.clone());

        struct Answered;
        impl Service for Answered {
            fn routine(&self, _: &R) -> Result<RR, Fault> {
                panic!("a question cannot write a Routine")
            }
            fn thread(&self, c: &T) -> Result<TR, Fault> {
                let T::Answer {
                    id,
                    question,
                    answer: thread::Answer::Questions { answers: Some(a) },
                } = c
                else {
                    panic!("expected a free-text answer")
                };
                assert_eq!(a.len(), 1);
                assert!(
                    matches!(&a[0].value, koru_session_protocol::QuestionAnswerValue::Text { text } if text == "Wednesday")
                );
                Ok(TR::Answered {
                    request: *id,
                    question: *question,
                    continued: true,
                    replayed: false,
                })
            }
        }
        let result = pending.run(&Answered);
        assert!(result.is_ok());
        let Write::Thread(T::Answer { question, .. }) = &pending.command else {
            unreachable!()
        };
        settle(CardId::Question(*question));
        self.receive(Reply::Receipt(self.scope, pending, result));
        assert_eq!(self.session.borrow().answered, 1);
    }
}

#[test]
fn retry_reuses_the_original_send_and_late_receipts_do_not_replace_the_next_card() {
    let _theme = crate::tests::lock_theme();
    let api = Receipts::default();
    let mut v = view(2);
    v.select(result(1));
    type_answer(&mut v, "original reply");
    let p = v.request_action(Action::Reply).unwrap();
    v.pending = Some(p.clone());
    v.session.borrow_mut().retries.insert(p.card, p.clone());
    v.receive(Reply::Receipt(v.scope, p.clone(), p.run(&api)));
    assert_eq!(v.problem, Some(Problem::Offline));
    let mut pages = Pages::new(vec![result(2)]);
    pages.version = stamp(2);
    pages.publish(&mut v);
    pages.drive(&mut v);
    assert!(v.current.as_ref().unwrap().settled);
    assert!(!v.request_action(Action::Reply).is_some());
    render(&mut v, Lang::En);
    let stale = v
        .controls()
        .into_iter()
        .find(|(_, s, _, _)| s == t(Lang::En, Key::BotsRetry))
        .unwrap()
        .0;
    let retry = v.session.borrow().retries.get(&p.card).unwrap().clone();
    assert_eq!(retry.id, p.id);
    v.pending = Some(retry.clone());
    v.activate(Action::Next);
    pages.drive(&mut v);
    assert_eq!(v.id(), Some(result(2).id()));
    type_answer(&mut v, "unrelated text");
    v.receive(Reply::Receipt(v.scope, retry.clone(), retry.run(&api)));
    assert_eq!(api.sends.borrow().len(), 1);
    assert_eq!(v.draft().text(), "unrelated text");
    assert_eq!(v.id(), Some(result(2).id()));
    assert_eq!(v.session.borrow().read, 1);
    assert!(!v.session.borrow().drafts.contains_key(&result(1).id()));
    render(&mut v, Lang::En);
    assert!(!v.accessible_action(stale, accesskit::Action::Click));
    assert!(!v.activate(Action::Retry(retry.id)));
}

#[test]
fn save_and_run_retry_only_the_unconfirmed_step_and_respect_a_concurrent_clear() {
    let _theme = crate::tests::lock_theme();
    let mut v = view(2);
    v.select(result(1));
    for a in [Action::Save, Action::Run] {
        let api = Receipts::default();
        let p = v.request_action(a).unwrap();
        let retry = p.clone();
        assert_eq!(p.run(&api), Err(Fault::Problem(Problem::Offline)));
        assert_eq!(retry.run(&api), Ok(()));
        assert_eq!(api.first.get(), 1);
        assert_eq!(api.done.borrow().len(), 1);
    }
    let cleared = Receipts::default();
    cleared.cleared.set(true);
    for a in [Action::Save, Action::Done] {
        let p = v.request_action(a).unwrap();
        assert_eq!(p.run(&cleared), Err(Fault::Already));
    }
    type_answer(&mut v, "original reply");
    let p = v.request_action(Action::Reply).unwrap();
    v.pending = Some(p.clone());
    v.receive(Reply::Receipt(v.scope, p.clone(), p.run(&cleared)));
    assert_eq!(v.session.borrow().read, 0);
    assert!(cleared.sends.borrow().is_empty());
    assert!(v.current.as_ref().unwrap().settled);
    assert_eq!(v.draft().text(), "original reply");
    render(&mut v, Lang::En);
    assert!(!v.controls.iter().any(|(_, a)| *a == Action::Reply));
    assert!(v.controls.iter().any(|(_, a)| *a == Action::Discard));
    assert!(v.controls.iter().any(|(_, a)| *a == Action::Copy));
    v.receive(Reply::Copied(v.scope, Some(result(1).id()), false));
    assert_eq!(v.draft().text(), "original reply");
    v.receive(Reply::Copied(v.scope, Some(result(1).id()), true));
    assert!(v.current.is_none());
    assert!(v.session.borrow().drafts.is_empty());
}

#[test]
fn draft_survives_another_bot_and_settlement_without_entering_counts_or_previews() {
    let _theme = crate::tests::lock_theme();
    let mut v = view(2);
    let q = question(42, false);
    v.select(q.clone());
    type_answer(&mut v, "never preview this");
    v.activate(Action::Next);
    v.select(result(2));
    assert!(v.draft().text().is_empty());
    v.open(
        v.scope,
        Open {
            bot: Some(uuid(1)),
            ..Default::default()
        },
    );
    v.open(v.scope, Default::default());
    v.select(q.clone());
    assert_eq!(v.inputs[0].borrow().value(), "never preview this");
    v.back();
    let pages = Pages::new(vec![]);
    pages.publish(&mut v);
    pages.drive(&mut v);
    render(&mut v, Lang::En);
    assert_eq!(total(v.rows.as_ref().unwrap().total), 0);
    assert!(v.controls.iter().any(|(_, a)| *a == Action::Draft(q.id())));
    assert!(
        !v.controls()
            .iter()
            .any(|(_, label, _, _)| label.contains("never preview"))
    );
    v.activate(Action::Draft(q.id()));
    assert_eq!(v.draft().text(), "never preview this");
    assert!(v.request_action(Action::Reply).is_none());
    v.activate(Action::Discard);
    assert!(v.session.borrow().drafts.is_empty());
}

#[test]
fn one_attached_card_never_opens_the_replacement_or_another_thread() {
    let _theme = crate::tests::lock_theme();
    let q = question(10, false);
    let thread = q.card.address.thread;
    let pages = Pages::new(vec![q.clone(), result(11)]);
    let mut v = view(2);
    let load = |v: &mut QueueView, p: &Pages| {
        p.publish(v);
        p.drive(v);
    };
    for (thread, id) in [(uuid(999), q.id()), (thread, CardId::Question(uuid(999)))] {
        v.select(q.clone());
        type_answer(&mut v, "keep");
        v.attach(thread, id);
        load(&mut v, &pages);
        assert!(v.current.is_none());
        assert!(!v.session.borrow().drafts[&q.id()].0.settled);
        assert!(matches!(v.take_target(), Some(Target::Return)));
    }
    v.attach(thread, q.id());
    load(&mut v, &pages);
    assert_eq!(v.id(), Some(q.id()));
    type_answer(&mut v, "mine");
    render(&mut v, Lang::En);
    assert!(!v.controls.iter().any(|(_, a)| matches!(
        a,
        Action::Next | Action::OpenThread | Action::Menu(_) | Action::Filter(_)
    )));
    let stale = v
        .controls()
        .into_iter()
        .find(|(_, s, _, _)| s == t(Lang::En, Key::AiComposerSend))
        .unwrap()
        .0;
    let replacement = Pages::new(vec![result(11)]);
    load(&mut v, &replacement);
    render(&mut v, Lang::En);
    assert!(v.current.as_ref().unwrap().settled);
    assert!(!v.accessible_action(stale, accesskit::Action::Click));
    assert!(v.request_action(Action::Reply).is_none());
    v.back();
    v.attach(thread, q.id());
    load(&mut v, &replacement);
    render(&mut v, Lang::En);
    assert_eq!(v.draft().text(), "mine");
    for action in [Action::Copy, Action::Discard] {
        assert!(v.controls.iter().any(|(_, a)| *a == action));
    }
    v.activate(Action::Discard);
    assert!(matches!(v.take_target(), Some(Target::Return)));
    assert!(v.session.borrow().drafts.is_empty());
}

#[test]
fn attached_approval_returns_on_its_own_receipt_only() {
    let _theme = crate::tests::lock_theme();
    let first = question(10, true);
    let next = question(11, true);
    let pages = Pages::new(vec![first.clone(), next.clone()]);
    let mut v = view(2);
    let open = |v: &mut QueueView, o: &Opened| {
        v.attach(o.card.address.thread, o.id());
        pages.publish(v);
        pages.drive(v);
        render(v, Lang::En);
    };
    open(&mut v, &first);
    let p = v.request_action(Action::Decide(0)).unwrap();
    v.pending = Some(p.clone());
    open(&mut v, &next);
    v.receive(Reply::Receipt(v.scope, p, Ok(())));
    assert_eq!(v.id(), Some(next.id()));
    assert!(v.take_target().is_none());
    let p = v.request_action(Action::Decide(1)).unwrap();
    v.pending = Some(p.clone());
    v.receive(Reply::Receipt(v.scope, p, Ok(())));
    assert!(matches!(v.take_target(), Some(Target::Return)));
    assert!(v.current.is_none() && v.seek.is_none());
    assert_eq!(v.session.borrow().answered, 2);
}

#[test]
fn disconnected_questions_continue_without_secrets_and_accept_only_a_receipt() {
    let _theme = crate::tests::lock_theme();
    let mut v = view(2);
    for approval in [false, true] {
        let mut o = question(10 + u128::from(approval), approval);
        o.card.item.question.as_mut().unwrap().provider_available = false;
        v.select(o);
        let action = if approval {
            Action::Decide(0)
        } else {
            type_answer(&mut v, "Wednesday");
            Action::Reply
        };
        render(&mut v, Lang::En);
        assert!(v.controls.iter().any(|(_, a)| *a == action));
        let pending = v.request_action(action).unwrap();
        assert!(
            matches!(&pending.command, Write::Thread(T::Answer { question, .. })
            if Some(CardId::Question(*question)) == v.id())
        );
        let stale = v
            .controls()
            .into_iter()
            .find(|(_, label, _, _)| {
                label
                    == t(
                        Lang::En,
                        if approval {
                            Key::AiToolApprove
                        } else {
                            Key::AiComposerSend
                        },
                    )
            })
            .unwrap()
            .0;
        v.pending = Some(pending.clone());
        v.receive(Reply::Receipt(v.scope, pending, Err(Fault::Already)));
        assert!(v.current.as_ref().unwrap().settled);
        assert_eq!(v.session.borrow().answered, 0);
        if !approval {
            assert_eq!(v.draft().text(), "Wednesday");
        }
        render(&mut v, Lang::En);
        assert!(v.request_action(action).is_none());
        assert!(!v.accessible_action(stale, accesskit::Action::Click));
    }
    for mixed in [false, true] {
        let mut o = question(20 + u128::from(mixed), false);
        let q = o.card.item.question.as_mut().unwrap();
        q.provider_available = false;
        let thread::Prompt::Questions { questions, .. } = &mut q.prompt else {
            unreachable!()
        };
        if mixed {
            let mut secret = questions[0].clone();
            secret.id = "secret".into();
            questions.push(secret);
        }
        questions.last_mut().unwrap().secret = true;
        v.select(o);
        render(&mut v, Lang::En);
        assert!(
            !v.controls
                .iter()
                .any(|(_, a)| matches!(a, Action::Reply | Action::Input(_)))
        );
        assert!(v.request_action(Action::Reply).is_none());
    }
}

#[test]
fn approval_question_failed_start_and_leadless_pause_use_the_opening_address() {
    let _theme = crate::tests::lock_theme();
    let mut v = view(6);
    v.select(question(1, true));
    assert!(
        matches!(v.request_action(Action::Decide(0)).unwrap().command,
        Write::Thread(T::Answer{question,answer:thread::Answer::Approval{decision:thread::ApprovalDecision::Approve,..},..}) if question==uuid(1))
    );
    v.select(question(2, false));
    type_answer(&mut v, "42");
    assert!(matches!(v.request_action(Action::Reply).unwrap().command,
        Write::Thread(T::Answer{question,answer:thread::Answer::Questions{answers:Some(values)},..}) if question==uuid(2)&&values[0].question_id=="q"));
    v.select(failed_start());
    assert!(
        matches!(v.request_action(Action::RetryStart).unwrap().command,
        Write::Thread(T::Retry{turn,expected_generation:Some(8),thread,..}) if turn==uuid(3)&&thread.as_uuid()==uuid(7003))
    );
    assert!(matches!(v.request_action(Action::Stop).unwrap().command,
        Write::Thread(T::Stop{turn,..}) if turn.id==uuid(3)&&turn.generation==8));
    v.select(paused_room("Launch planning"));
    assert!(
        matches!(v.request_action(Action::Continue).unwrap().command,
        Write::Thread(T::ContinueRoom{thread,target,..}) if thread.as_uuid()==uuid(7004)&&target==uuid(98))
    );
    assert!(matches!(v.request_action(Action::Stop).unwrap().command,
        Write::Thread(T::StopRoom{thread,target,..}) if thread.as_uuid()==uuid(7004)&&target==uuid(98)));
    render(&mut v, Lang::Ar);
}

#[test]
fn pass_through_six_cards_in_five_threads_stops_with_two_then_rechecks_zero() {
    let _theme = crate::tests::lock_theme();
    let mut paused = result(20);
    let room = paused.card.address.thread;
    paused.card.address.bot = None;
    paused.card.address.room = true;
    paused.card.address.routine = None;
    paused.card.address.order.id = CardId::Pause {
        thread: room,
        target: uuid(200),
    };
    paused.card.address.order.to_read = false;
    paused.card.address.result_sequence = None;
    let mut last = question(5, false);
    last.card.address.thread = uuid(7004);
    last.card.item.question.as_mut().unwrap().thread = ChatId::from_uuid(uuid(7004));
    let mut service = Pages::new(vec![
        question(2, true),
        question(3, false),
        question(4, false),
        last,
        paused,
        result(1),
    ]);
    assert_eq!(
        service
            .items
            .iter()
            .map(|o| o.card.address.thread)
            .collect::<HashSet<_>>()
            .len(),
        5
    );
    let mut v = view(6);
    service.publish(&mut v);
    service.drive(&mut v);
    render(&mut v, Lang::En);
    assert!(v.controls().iter().any(|(_, s, _, _)| s == "Review 6"));
    v.activate(Action::Start);
    for _ in 0..6 {
        service.drive(&mut v);
        let id = v.id().unwrap();
        match id {
            CardId::Question(q) if q == uuid(4) || q == uuid(5) => {
                v.activate(Action::Next);
            }
            _ => {
                let a = match id {
                    CardId::Question(q) if q == uuid(2) => Action::Decide(0),
                    CardId::Question(_) => {
                        type_answer(&mut v, "Yes");
                        Action::Reply
                    }
                    CardId::Pause { .. } => Action::Continue,
                    CardId::Result(_) => Action::Done,
                    _ => panic!("unexpected task"),
                };
                let p = v.request_action(a).unwrap();
                v.pending = Some(p.clone());
                v.receive(Reply::Receipt(v.scope, p, Ok(())));
                service.items.retain(|o| o.id() != id);
                service.version.assign_summary_rev += 1;
                service.publish(&mut v);
            }
        }
    }
    service.drive(&mut v);
    assert!(v.ended && v.current.is_none());
    assert_eq!(v.rows.as_ref().unwrap().rows.len(), 2);
    assert_eq!(v.session.borrow().answered, 3);
    assert_eq!(v.session.borrow().read, 1);
    v.activate(Action::Start);
    for _ in 0..2 {
        service.drive(&mut v);
        type_answer(&mut v, "Yes");
        let p = v.request_action(Action::Reply).unwrap();
        v.pending = Some(p.clone());
        v.receive(Reply::Receipt(v.scope, p, Ok(())));
        service.items.remove(0);
        service.version.assign_summary_rev += 1;
        service.publish(&mut v);
    }
    service.drive(&mut v);
    assert_eq!(total(v.rows.as_ref().unwrap().total), 0);
    assert!(v.ended && v.current.is_none());
    assert_eq!(v.session.borrow().answered, 5);
}

#[test]
fn retention_reloads_the_right_slice_and_refuses_the_old_boot_and_filter() {
    let _theme = crate::tests::lock_theme();
    let mut pages = Pages::new((1..=805).map(|i| question(i, false)).collect());
    let mut v = view(805);
    pages.publish(&mut v);
    pages.drive(&mut v);
    for _ in 0..3 {
        v.activate(Action::MoreRows);
        pages.drive(&mut v);
    }
    let slice = &v.rows.as_ref().unwrap().rows;
    assert_eq!(slice.len(), 600);
    assert_eq!(slice[0].first.order.id, CardId::Question(uuid(201)));
    render(&mut v, Lang::En);
    assert!(v.frame.as_ref().unwrap().named("Waiting row").count() < 40);
    let delayed = v.request().unwrap();
    let answer = delayed.run(&pages).unwrap();
    pages.version.engine_boot = uuid(3000);
    pages.publish(&mut v);
    v.activate(Action::Earlier);
    pages.drive(&mut v);
    v.receive(Reply::List(v.scope, delayed.epoch, stamp(1), Ok(answer)));
    assert_eq!(
        v.rows.as_ref().unwrap().rows[0].first.order.id,
        CardId::Question(uuid(1))
    );
    let delayed = v.request().unwrap();
    let answer = delayed.run(&pages).unwrap();
    v.activate(Action::Filter(Some(Filter::ListedBot(uuid(1)))));
    pages.drive(&mut v);
    v.receive(Reply::List(
        v.scope,
        delayed.epoch,
        pages.version,
        Ok(answer),
    ));
    assert!(v.rows.as_ref().unwrap().rows.is_empty());
}

fn failed_start() -> Opened {
    let mut f = result(3);
    f.card.address.order.id = CardId::FailedStart {
        turn: uuid(3),
        generation: 8,
    };
    f.card.item.failed_start = Some(routine::FailedStart {
        turn: uuid(3),
        generation: 8,
        worker: None,
        session: None,
        thread: ChatId::from_uuid(f.card.address.thread),
        reason: "offline".into(),
        peer: None,
        thread_kind: None,
    });
    f.card.address.order.to_read = false;
    f.card.address.routine = None;
    f.card.address.result_sequence = None;
    f
}

fn paused_room(name: &str) -> Opened {
    let mut room = result(4);
    room.card.address.bot = None;
    room.card.address.room = true;
    room.card.address.order.id = CardId::Pause {
        thread: uuid(7004),
        target: uuid(98),
    };
    room.card.address.order.to_read = false;
    room.card.address.routine = None;
    room.card.address.result_sequence = None;
    room.card.item.name = name.into();
    room.card.item.preview.clear();
    room.text.clear();
    room.card.item.room_hop_pause = Some(koru_ai_core::bots::references::RoomHopPause {
        thread: room.card.address.thread,
        target: uuid(98),
        hop_count: 7,
        hop_limit: 12,
    });
    room
}

#[test]
fn every_card_has_complete_localized_messages_and_action_names() {
    let _theme = crate::tests::lock_theme();
    let mut v = view(5);
    for l in Lang::ALL {
        for o in [
            question(1, false),
            question(2, true),
            failed_start(),
            result(5),
            paused_room("Launch planning"),
        ] {
            let id = o.id();
            v.select(o);
            if !v.inputs.is_empty() {
                type_answer(&mut v, "Answer");
            }
            render(&mut v, l);
            let labels: Vec<_> = v
                .controls()
                .into_iter()
                .map(|(_, label, ..)| label)
                .collect();
            for s in &labels {
                assert!(
                    !s.contains(['{', '}']),
                    "Unfilled {l:?} label for {id:?} — {s}"
                );
            }
            if matches!(id, CardId::Pause { .. }) {
                for (key, n) in [(Key::RoomChatPause, 7), (Key::RoomChatContinue, 12)] {
                    let label = t(l, key).replace("{count}", &number(l, n));
                    assert!(labels.contains(&label), "Missing {label} in {labels:?}");
                }
            }
        }
    }
}

#[test]
fn reading_column_groups_related_actions_and_header_keeps_its_menu() {
    let _theme = crate::tests::lock_theme();
    let mut doc =
        koru_core::schema::WorkspaceDoc::create(koru_core::WorkspaceId::new(), "Queue").unwrap();
    for l in [Lang::En, Lang::Ar, Lang::De] {
        for width in [245., 355., 600., 1450.] {
            // A 355-unit pane can fit some translations side by side and
            // wrap others. Check the resulting order and separation, with a
            // smaller pane forcing a second line even for the shortest CTA.
            let check_pair = |first: koru_draw::geometry::Rect,
                              second: koru_draw::geometry::Rect| {
                let inline = second.y < first.y + first.h;
                if inline {
                    let (left, right) = if l.is_rtl() {
                        (second, first)
                    } else {
                        (first, second)
                    };
                    assert!(
                        left.x + left.w < right.x,
                        "{l:?} {width} {left:?} {right:?}"
                    );
                    assert!(
                        (first.y + first.h * 0.5 - second.y - second.h * 0.5).abs() < 0.1,
                        "{l:?} {width} {first:?} {second:?}"
                    );
                } else {
                    assert!(second.y > first.y + first.h);
                }
                inline
            };
            let mut v = view(6);
            v.set_viewport(width, 720.);
            render(&mut v, l);
            let frame = v.frame.as_ref().unwrap();
            let heading = frame.node(Id::surface("waiting", "title")).unwrap().rect;
            let go = frame.node(v.key_for(Action::Start)).unwrap().rect;
            let search = frame.node(v.key_for(Action::Input(0))).unwrap().rect;
            let chip = frame
                .node(v.key_for(Action::Filter(Some(Filter::ListedBot(uuid(2))))))
                .unwrap()
                .rect;
            assert!(go.y > heading.y && chip.y > search.y);
            if width >= 600. {
                assert!(check_pair(heading, search));
                assert!(check_pair(chip, go));
            }
            v.select(result(1));
            type_answer(&mut v, "Hello");
            render(&mut v, l);
            let f = v.frame.as_ref().unwrap();
            let rect = |a| f.node(v.key_for(a)).unwrap().rect;
            let body = f.node(Id::surface("waiting", "body")).unwrap().rect;
            assert!(
                body.w <= koru_ai_ui::CONTENT_MAX_W + 0.1
                    && (body.x * 2. + body.w - width).abs() < 0.1
            );
            let menu = rect(Action::Menu(uuid(2)));
            let avatar = f.rect_of("Routine review face").unwrap();
            assert!(menu.y < avatar.y);
            let done = rect(Action::Done);
            let next = rect(Action::Next);
            let inline = check_pair(done, next);
            if width >= 600. {
                assert!(inline);
            }
            let input = rect(Action::Input(0));
            let send = rect(Action::Reply);
            assert!(input.y > next.y);
            let inline = check_pair(input, send);
            if width >= 355. {
                assert!(inline);
            }
            assert!(v.context_menu(&mut doc, avatar.x + 5., avatar.y + 5.));
            assert!(matches!(v.menu,Some(Menu::Bot(id)) if id==uuid(2)));
            v.activate(Action::Cancel);
            v.select(paused_room("Launch planning"));
            render(&mut v, l);
            let header = v
                .frame
                .as_ref()
                .unwrap()
                .node(Id::surface("waiting", "card-title"))
                .unwrap();
            assert!(
                matches!(&header.label,Some(koru_draw::el::Name::Text(s)) if s.contains("Launch planning")&&s.contains(t(l,Key::QueueRoom)))
            );
        }
    }
}

#[test]
fn exhausted_room_and_bot_chats_are_named_after_the_last_row_disappears() {
    let _theme = crate::tests::lock_theme();
    let l = crate::format::lang();
    for (opened, root, filter, expected) in [
        (
            paused_room("Launch planning"),
            None,
            Filter::Room(uuid(7004)),
            "Launch planning",
        ),
        (
            paused_room(""),
            None,
            Filter::Room(uuid(7004)),
            t(l, Key::QueueRoom),
        ),
        (
            question(1, true),
            Some(uuid(2)),
            Filter::Chats(uuid(2)),
            t(l, Key::ChatsTitle),
        ),
    ] {
        let mut v = view(2);
        v.select(opened);
        v.root = root;
        v.filter = Some(filter);
        v.activate(Action::Next);
        let pages = Pages::new(vec![result(5)]);
        pages.publish(&mut v);
        pages.drive(&mut v);
        assert!(v.transition.is_none());
        let (toast, _) = v.transition_toast.as_ref().unwrap();
        assert!(toast.message().contains(expected));
        let expires = Instant::now() + Duration::from_secs(10);
        assert!(toast.alpha(expires).is_none());
        let positions = |v: &QueueView| {
            v.controls()
                .into_iter()
                .map(|(key, _, rect, _)| (key, rect.y))
                .collect::<Vec<_>>()
        };
        render(&mut v, l);
        let before = positions(&v);
        assert!(!before.is_empty());
        v.visible = true;
        v.deadline = Some(expires + Duration::from_secs(1));
        assert!(v.tick(expires));
        assert!(v.transition_toast.is_none());
        render(&mut v, l);
        assert_eq!(before, positions(&v));
        assert_eq!(v.id(), Some(result(5).id()));
        assert_eq!(
            v.filter,
            Some(if root.is_some() {
                Filter::Routine(uuid(35))
            } else {
                Filter::ListedBot(uuid(2))
            })
        );
    }
}

#[test]
fn chips_keep_the_room_and_count_in_view_and_faces_outside_text() {
    use koru_ui::chip::Chip as FilterChip;
    let _theme = crate::tests::lock_theme();
    let mut v = view(6);
    let room = Filter::Room(uuid(651));
    let bot = v.chips[0].filter;
    v.chips[0].label = "Atlas · أطلس".repeat(42);
    v.chips.push(Chip {
        filter: Filter::Routine(uuid(35)),
        label: "Daily".into(),
        count: 2,
        avatar: None,
    });
    v.chips.push(Chip {
        filter: room,
        label: "Launch planning".into(),
        count: 1,
        avatar: None,
    });
    for l in Lang::ALL {
        for (width, selected) in [(600., room), (355., room), (355., bot)] {
            v.filter = Some(selected);
            v.set_viewport(width, 720.);
            let room_chip = &mut v.chips[2];
            room_chip.label = if width == 600. {
                "Launch planning".into()
            } else {
                "Launch planning · غرفة العمل".repeat(42)
            };
            render(&mut v, l);
            let frame = v.frame.as_ref().unwrap();
            let more = frame.node(v.key_for(Action::Overflow));
            assert_eq!(more.is_some(), width == 355.);
            assert!(frame.node(v.key_for(Action::Filter(None))).is_none());
            for chip in v
                .chips
                .iter()
                .filter(|c| width == 600. || c.filter == selected)
            {
                let key = v.key_for(Action::Filter(Some(chip.filter)));
                let node = frame.node(key).unwrap();
                let at = node.rect;
                assert!(at.x >= 0. && at.x + at.w <= width);
                if let Some(more) = more {
                    assert_eq!(more.rect.x < at.x, l.is_rtl());
                }
                assert_eq!(at.h, FilterChip::H);
                assert!(at.w <= 178. && at.w > 50., "{l:?} {at:?}");
                let Some(koru_draw::el::Name::Text(name)) = &node.label else {
                    panic!("filter label")
                };
                assert!(name.ends_with(&number(l, chip.count)) && name.contains(&chip.label));
                if chip.filter == room {
                    assert!(name.contains(t(l, Key::QueueRoom)));
                }
            }
        }
    }
}

impl QueueView {
    pub(crate) fn open_inbox_result_fixture(&mut self, from_row: bool) {
        self.rows = Some(rows(3));
        assert!(self.activate(if from_row {
            Action::View(result(1).id())
        } else {
            Action::Start
        }));
        self.seek = None;
        self.select(result(1));
    }
}

#[test]
fn chip_overflow_shows_only_hidden_filters_after_selection_and_resize() {
    let _theme = crate::tests::lock_theme();
    for lang in [Lang::En, Lang::Ar] {
        let mut v = view(7);
        for (index, name) in [
            "Audience Finder",
            "Daily Suggestions",
            "Growth team",
            "Scout",
        ]
        .iter()
        .enumerate()
        {
            v.chips.push(Chip {
                filter: Filter::ListedBot(uuid(20 + index as u128)),
                label: (*name).to_owned(),
                count: 1,
                avatar: Some(index as u8),
            });
        }
        v.set_viewport(350., 700.);
        for pass in 0..2 {
            render(&mut v, lang);
            let action = |c: &Chip| Action::Filter(Some(c.filter));
            let hidden: Vec<_> = v
                .chips
                .iter()
                .map(action)
                .filter(|a| v.frame.as_ref().unwrap().node(v.key_for(*a)).is_none())
                .collect();
            assert!(!hidden.is_empty() && hidden.len() < v.chips.len());
            if pass == 1 {
                assert!(!hidden.contains(&Action::Filter(v.filter)));
            }
            v.activate(Action::Overflow);
            render(&mut v, lang);
            assert_eq!(
                v.controls.iter().map(|(_, a)| *a).collect::<Vec<_>>(),
                hidden
            );
            assert!(v.frame.as_ref().unwrap().rect_of("Inbox avatar").is_some());
            if pass == 0 {
                v.activate(*hidden.last().unwrap());
            } else {
                v.set_viewport(1000., 700.);
                render(&mut v, lang);
                assert!(v.menu.is_none());
            }
        }
    }
}

#[test]
fn inbox_chips_toggle_in_place_and_review_uses_the_bot_card() {
    let _theme = crate::tests::lock_theme();
    let mut v = view(3);
    let filter = Action::Filter(Some(Filter::ListedBot(uuid(2))));
    for width in [375., 600., 1100.] {
        v.set_viewport(width, 720.);
        render(&mut v, Lang::En);
        let rect = |v: &QueueView, action| {
            v.frame
                .as_ref()
                .unwrap()
                .node(v.key_for(action))
                .unwrap()
                .rect
        };
        let before = rect(&v, filter);
        assert!(v.activate(filter));
        assert!(v.at_inbox_root() && v.inbox_place().is_none());
        assert!(v.rows.is_some() && !v.dirty);
        render(&mut v, Lang::En);
        assert_eq!(before, rect(&v, filter));
        assert!(
            !v.controls
                .iter()
                .any(|(_, a)| matches!(a, Action::Back | Action::Filter(None)))
        );
        assert!(v.controls().iter().any(|(_, s, _, _)| s == "Review 3"));
        assert!(v.activate(filter));
        assert!(v.filter.is_none() && v.rows.is_some());
    }
    v.select(result(1));
    render(&mut v, Lang::En);
    let frame = v.frame.as_ref().unwrap();
    assert!(frame.rect_of("Routine review page bar").is_some());
    let divider = frame.rect_of("Routine review divider").unwrap();
    let composer = frame.rect_of("Reply field").unwrap();
    assert_eq!((divider.x, divider.w), (composer.x, composer.w));
    assert_eq!(divider.w, koru_ai_ui::CONTENT_MAX_W);
    assert!(divider.y < frame.rect_of("Routine review answers").unwrap().y);
    assert!(
        frame
            .rect_of("Routine review pill")
            .is_some_and(|r| r.w > 0.)
    );
    assert!(v.controls.iter().any(|(_, a)| *a == Action::OpenThread));
    assert!(
        v.controls
            .iter()
            .all(|(_, a)| !matches!(a, Action::Filter(_)))
    );
    assert!(v.controls().iter().any(|(_, s, _, _)| s == "Back to Inbox"));
}

#[test]
fn inbox_selection_quotes_the_visible_result_in_its_bots_chat() {
    use winit::keyboard::{Key as Input, ModifiersState};
    let _theme = crate::tests::lock_theme();
    let mut ws =
        koru_core::schema::WorkspaceDoc::create(koru_core::WorkspaceId::new(), "Test").unwrap();
    let mut v = view(3);
    let mut opened = result(1);
    opened.text = "**Résumé** for today".into();
    v.select(opened.clone());
    render(&mut v, Lang::En);
    let words = v
        .frame
        .as_ref()
        .unwrap()
        .rect_of(koru_ai_ui::ReviewBody::WORDS)
        .unwrap();
    let y = words.y + 8.;
    assert!(v.mouse_down(&mut ws, words.x + 1., y, false));
    assert!(v.mouse_move(words.x + words.w - 1., y));
    assert!(v.mouse_up(&mut ws));
    assert_eq!(
        v.review_body.borrow().selected(uuid(1)),
        Some("Résumé for today")
    );
    assert!(v.mouse_double_click(&ws, words.x + 8., y));
    assert_eq!(v.review_body.borrow().selected(uuid(1)), Some("Résumé"));
    let mods = if cfg!(target_os = "macos") {
        ModifiersState::SUPER
    } else {
        ModifiersState::CONTROL
    };
    assert!(v.key(&mut ws, &Input::Character("l".into()), None, mods));
    assert!(
        matches!(v.take_target(),Some(Target::Quote(row,passage)) if row.main_chat.as_uuid()==uuid(820) && passage=="Résumé")
    );
    assert!(v.review_body.borrow().selected(uuid(1)).is_none());
    assert!(v.mouse_double_click(&ws, words.x + 8., y));
    opened.card.address.order.id = CardId::Result(uuid(2));
    opened.card.item.occurrence = uuid(2);
    v.select(opened);
    render(&mut v, Lang::En);
    assert!(v.review_body.borrow().selected(uuid(2)).is_none());
}

#[test]
fn inbox_keeps_the_reply_visible_and_copying_the_result_preserves_the_draft() {
    let _theme = crate::tests::lock_theme();
    let mut v = view(3);
    let mut opened = result(1);
    opened.text = "### Highlights\n\n- A long **result**\n\n".repeat(30);
    let id = opened.id();
    v.select(opened);
    type_answer(&mut v, "keep this draft");
    for width in [320., 400., 480., 800.] {
        v.set_viewport(width, 520.);
        v.scroll = 0.;
        render(&mut v, Lang::En);
        let at = |v: &QueueView, a| v.frame.as_ref().unwrap().node(v.key_for(a)).unwrap().rect;
        let field = at(&v, Action::Input(0));
        assert!(field.y + field.h <= 520. && field.y > 350., "{field:?}");
        assert!(at(&v, Action::CopyResult).y < field.y);
        v.scroll = 200.;
        render(&mut v, Lang::En);
        assert!(v.scroll > 0.);
        assert_eq!(at(&v, Action::Input(0)).y, field.y);
    }
    v.receive(Reply::Copied(v.scope, None, true));
    assert_eq!(v.id(), Some(id));
    assert_eq!(v.draft().text(), "keep this draft");
    v.activate(Action::Menu(uuid(2)));
    v.activate(Action::Filter(Some(Filter::Routine(uuid(35)))));
    assert_eq!(v.root, None);
    assert_eq!(v.filter, Some(Filter::Routine(uuid(35))));
}

#[test]
fn floating_reply_picker_and_voice_stay_with_their_card() {
    use koru_ai_ui::ComputerPickerKind;
    use koru_dictation::DictationAction::*;
    let _theme = crate::tests::lock_theme();
    let mut v = view(2);
    v.floating = true;
    v.set_viewport(400., 568.);
    v.select(result(1));
    render(&mut v, Lang::En);
    let plus = v
        .frame
        .as_ref()
        .unwrap()
        .node(v.key_for(Action::AddContext))
        .unwrap()
        .rect;
    assert!(v.activate(Action::AddContext));
    render(&mut v, Lang::En);
    let popup = v.frame.as_ref().unwrap().node(elements::LIST).unwrap().rect;
    assert!(
        (popup.y + popup.h + 4. - plus.y).abs() < 0.1,
        "{popup:?} {plus:?}"
    );
    assert!(v.activate(Action::InsertPath(ComputerPickerKind::File)));
    assert_eq!(v.take_reply_picker(), Some(ComputerPickerKind::File));
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("review notes.txt");
    assert!(v.insert_reply_path(&path));
    assert!(v.draft().text().contains("review notes.txt"));
    assert!(!v.insert_reply_path(&path));
    let draft = v.draft().text();
    assert!(v.activate(Action::Dictate));
    assert!(v.take_reply_voice());
    assert!(!v.take_reply_voice());
    assert!(v.dictate_reply(&Begin { generation: 5 }));
    assert!(v.dictate_reply(&Update {
        generation: 5,
        text: "partial".into()
    }));
    assert_eq!(v.draft().text(), draft);
    assert!(v.dictate_reply(&Cancel { generation: 5 }));
    assert_eq!(v.draft().text(), draft);
    assert!(v.dictate_reply(&Begin { generation: 6 }));
    assert!(!v.dictate_reply(&Commit {
        generation: 5,
        text: "stale".into()
    }));
    assert!(v.dictate_reply(&Commit {
        generation: 6,
        text: "confirmed".into()
    }));
    assert!(v.draft().text().contains("confirmed"));
    render(&mut v, Lang::En);
    assert!(v.controls.iter().any(|(_, a)| *a == Action::Reply));
    assert!(v.activate(Action::AddContext));
    assert!(v.activate(Action::InsertPath(ComputerPickerKind::Folder)));
    assert_eq!(v.take_reply_picker(), Some(ComputerPickerKind::Folder));
    assert!(v.dictate_reply(&Begin { generation: 7 }));
    v.select(result(2));
    assert!(!v.insert_reply_path(&path));
    assert!(!v.dictate_reply(&Commit {
        generation: 7,
        text: "late".into()
    }));
    assert!(!v.draft().has_text());
}

#[test]
fn floating_schedule_changes_do_not_handle_the_result_or_discard_its_draft() {
    let _theme = crate::tests::lock_theme();
    let mut v = view(2);
    v.floating = true;
    v.select(result(1));
    type_answer(&mut v, "Keep this");
    for (revision, enabled) in [(7, false), (8, true)] {
        let action = Action::SetEnabled {
            routine: uuid(35),
            revision,
            enabled,
        };
        render(&mut v, Lang::En);
        assert!(v.controls.iter().any(|(_, a)| *a == action));
        let pending = v.request_action(action).unwrap();
        assert!(!pending.settles);
        assert!(matches!(&pending.command, Write::Routine(R::Enable {
            routine, bot, revision: rev, enabled: on, ..
        }) if *routine == uuid(35) && bot.as_uuid() == uuid(2) && *rev == revision && *on == enabled));
        v.pending = Some(pending.clone());
        v.reset_controls();
        assert!(v.advancing_frame.is_some());
        assert!(!v.activate(action));
        v.receive(Reply::Receipt(v.scope, pending, Ok(())));
        assert_eq!(v.id(), Some(result(1).id()));
        assert_eq!(v.draft().text(), "Keep this");
        assert_eq!(v.session.borrow().read, 0);
        assert!(v.notice.is_none() && v.seek.is_none());
        v.catalog[0].share.revision += 1;
        v.catalog[0].share.enabled = enabled;
        assert!(v.request_action(action).is_none());
    }
}

#[test]
fn review_page_groups_actions_with_the_title_and_schedule_with_usage() {
    let _theme = crate::tests::lock_theme();
    let mut v = view(18);
    let mut opened = result(1);
    opened.card.item.name = "Fetch the news again".into();
    opened.run = Some(Arc::new(koru_ai_core::bots::routines::RoutineRunReport {
        took_ms: Some(9_000),
        tokens: Some(koru_ai_core::bots::routines::RunTokens {
            input: Some(38_000),
            output: Some(1_000),
            ..Default::default()
        }),
        ..Default::default()
    }));
    v.catalog[0].share.next_due_ms = Some(chrono::Utc::now().timestamp_millis() + 120_000);
    v.select(opened);
    for lang in Lang::ALL {
        for width in [318., 1080.] {
            v.set_viewport(width, 720.);
            render(&mut v, lang);
            let frame = v.frame.as_ref().unwrap();
            let rect = |a| frame.node(v.key_for(a)).unwrap().rect;
            let title = frame.rect_of("Review routine name").unwrap();
            let metrics = rect(Action::Metrics(uuid(35)));
            let edit = rect(Action::Edit(uuid(35)));
            let facts = rect(Action::RunDetails);
            let schedule = frame.rect_of("Routine review schedule").unwrap();
            assert!((title.centre().1 - metrics.centre().1).abs() < 1.);
            assert_eq!(metrics.y, edit.y);
            assert!(facts.y > metrics.y);
            let distance = |a: koru_draw::geometry::Rect, b: koru_draw::geometry::Rect| {
                if lang.is_rtl() {
                    a.x - b.x - b.w
                } else {
                    b.x - a.x - a.w
                }
            };
            assert!(
                (-0.1..=9.).contains(&distance(title, metrics)),
                "{lang:?} {title:?} {metrics:?}"
            );
            assert!(distance(metrics, edit) >= -0.1);
            if width > 900. {
                assert!((facts.centre().1 - schedule.centre().1).abs() < 1.);
                assert!((0.0..24.0).contains(&distance(schedule, facts)));
            }
        }
    }
}

#[test]
fn floating_review_keeps_the_routine_pager_and_reply_in_place() {
    let _theme = crate::tests::lock_theme();
    let mut v = view(79);
    v.floating = true;
    Arc::get_mut(v.snapshot.as_mut().unwrap())
        .unwrap()
        .features
        .importance = true;
    let mut opened = result(2);
    opened.text = "A long result with several paragraphs.\n\n".repeat(45);
    opened.card.item.name = "Random question every 2 minutes".into();
    opened.run = Some(Arc::new(koru_ai_core::bots::routines::RoutineRunReport {
        took_ms: Some(124_000),
        tokens: Some(koru_ai_core::bots::routines::RunTokens {
            input: Some(1_300_000),
            output: Some(100_000),
            ..Default::default()
        }),
        ..Default::default()
    }));
    v.catalog[0].share.next_due_ms = Some(chrono::Utc::now().timestamp_millis() + 120_000);
    v.select(opened);
    for lang in Lang::ALL {
        for width in [320., 400., 700.] {
            v.set_viewport(width, 568.);
            v.scroll = 0.;
            render(&mut v, lang);
            let rect =
                |v: &QueueView, a| v.frame.as_ref().unwrap().node(v.key_for(a)).unwrap().rect;
            let menu = rect(&v, Action::Menu(uuid(2)));
            let field = rect(&v, Action::Input(0));
            assert!(
                v.controls
                    .iter()
                    .all(|(_, a)| !matches!(a, Action::Filter(_)))
            );
            assert!(field.y > 470.);
            let details = rect(&v, Action::RunDetails);
            let schedule = rect(
                &v,
                Action::SetEnabled {
                    routine: uuid(35),
                    revision: 7,
                    enabled: false,
                },
            );
            if width == 700. {
                assert!((rect(&v, Action::NextCard).centre().1 - menu.centre().1).abs() < 1.);
                assert!((details.centre().1 - schedule.centre().1).abs() < 1.);
            }
            assert!(menu.y < schedule.y);
            assert!(
                !v.controls
                    .iter()
                    .any(|(_, a)| matches!(a, Action::Edit(_) | Action::Metrics(_)))
            );
            assert!(!v.controls.iter().any(|(_, a)| *a == Action::Back));
            v.scroll = 180.;
            render(&mut v, lang);
            assert!(v.scroll > 0.);
            assert_eq!(rect(&v, Action::Menu(uuid(2))), menu);
            assert_eq!(rect(&v, Action::Input(0)), field);
        }
    }
    v.set_viewport(400., 568.);
    render(&mut v, Lang::En);
    for (a, width) in [
        (Action::More(result(2).id()), 218.),
        (Action::Menu(uuid(2)), 248.),
        (Action::RunDetails, 256.),
    ] {
        let anchor = v.frame.as_ref().unwrap().node(v.key_for(a)).unwrap().rect;
        assert!(v.activate(a));
        render(&mut v, Lang::En);
        let popup = v.frame.as_ref().unwrap().node(elements::LIST).unwrap().rect;
        assert_eq!(popup.w, width);
        if matches!(a, Action::More(_)) {
            assert!(v.controls.iter().any(|(_, a)| *a == Action::Edit(uuid(35))));
            assert!((anchor.x + anchor.w - popup.x - popup.w).abs() < 1.);
            assert!(
                v.controls
                    .iter()
                    .any(|(_, a)| matches!(a, Action::Clear(c) if c.count == 79))
            );
        } else if a == Action::RunDetails {
            assert!(
                v.controls
                    .iter()
                    .any(|(_, a)| *a == Action::Metrics(uuid(35)))
            );
        } else {
            assert!((anchor.x - popup.x).abs() < 1., "{anchor:?} {popup:?}");
        }
        assert!(v.back_in_inbox());
        assert!(v.current.is_some());
        render(&mut v, Lang::En);
    }
    assert!(v.back_in_inbox());
    assert!(v.current.is_none());
}

#[test]
fn row_popup_is_anchored_and_dismissal_keeps_the_list() {
    let _theme = crate::tests::lock_theme();
    let mut v = view(6);
    let mut doc =
        koru_core::schema::WorkspaceDoc::create(koru_core::WorkspaceId::new(), "Queue").unwrap();
    v.set_viewport(720., 640.);
    render(&mut v, Lang::En);
    let a = Action::More(result(1).id());
    let button = v.frame.as_ref().unwrap().node(v.key_for(a)).unwrap().rect;
    let row = v
        .frame
        .as_ref()
        .unwrap()
        .node(v.key_for(Action::View(result(1).id())))
        .unwrap()
        .rect;
    for x in [row.x + 24., row.x + row.w - 15.] {
        let y = row.centre().1;
        assert!(v.context_menu(&mut doc, x, y));
        render(&mut v, Lang::En);
        let popup = v.frame.as_ref().unwrap().node(elements::LIST).unwrap().rect;
        assert!(popup.x >= 8. && popup.x + popup.w <= 712.);
        assert_eq!(popup.x, if x < 360. { x + 4. } else { x - popup.w - 4. });
        assert_eq!(popup.y, y + 4.);
        assert!(v.activate(Action::Cancel));
        render(&mut v, Lang::En);
    }
    let (x, y) = button.centre();
    for (px, py) in [row.centre(), (x, y)] {
        v.mouse_move(px, py);
        render(&mut v, Lang::En);
        let plate = v
            .frame
            .as_ref()
            .unwrap()
            .named("Waiting result")
            .next()
            .unwrap();
        assert!(plate.state.hovered && plate.rect.contains(x, y));
    }
    assert!(v.mouse_down(&mut doc, x, y, false));
    render(&mut v, Lang::En);
    let popup = v.frame.as_ref().unwrap().node(elements::LIST).unwrap().rect;
    assert!(
        popup.w < 300. && popup.y >= button.y + button.h,
        "{popup:?} {button:?}"
    );
    assert!(
        v.controls
            .iter()
            .all(|(_, a)| !matches!(a, Action::View(_)))
    );
    assert!(v.mouse_down(&mut doc, 2., 2., false));
    render(&mut v, Lang::En);
    assert!(v.menu.is_none() && v.current.is_none());
    assert_eq!(
        v.frame.as_ref().unwrap().node(v.key_for(a)).unwrap().rect.y,
        button.y
    );
}

#[test]
fn opening_a_card_keeps_the_list_visible_and_inert_until_the_read_finishes() {
    let _theme = crate::tests::lock_theme();
    for action in [Action::Start, Action::View(result(1).id())] {
        let mut v = view(2);
        let pages = Pages::new(vec![result(1), result(2)]);
        render(&mut v, Lang::En);
        let key = v.key_for(action);
        let before = v.frame.as_ref().unwrap().node(key).unwrap().rect;
        assert!(v.activate(action));
        v.paint(&mut Scene::new(), Affine::IDENTITY, Lang::En);
        assert_eq!(
            v.advancing_frame.as_ref().unwrap().node(key).unwrap().rect,
            before
        );
        assert!(v.controls().is_empty() && !v.activate(action));
        v.set_viewport(600., 680.);
        v.paint(&mut Scene::new(), Affine::IDENTITY, Lang::En);
        assert!(
            v.advancing_frame
                .as_ref()
                .unwrap()
                .rect_of("Queue heading")
                .is_some()
        );
        assert!(v.back_from_inbox_card());
        assert!(v.at_inbox_root() && v.advancing_frame.is_none());
        render(&mut v, Lang::En);
        assert!(v.activate(action));
        pages.drive(&mut v);
        assert_eq!(v.id(), Some(result(1).id()));
        assert!(v.advancing_frame.is_none());
        render(&mut v, Lang::En);
    }
}

#[test]
fn routine_filter_keeps_the_card_under_the_menu_until_the_next_result_arrives() {
    let _theme = crate::tests::lock_theme();
    let pages = Pages::new(vec![result(1), result(2)]);
    let mut v = view(2);
    v.select(result(2));
    let choice = Action::Filter(Some(Filter::Routine(uuid(35))));
    assert!(v.activate(Action::Menu(uuid(2))));
    for width in [270., 334., 640.] {
        v.set_viewport(width, 720.);
        render(&mut v, Lang::En);
        let panel = v.frame.as_ref().unwrap().rect_of("Queue popover").unwrap();
        assert!(panel.x >= 16. && panel.x + panel.w <= width - 16.);
    }
    assert!(v.activate(choice));
    let frame = v.advancing_frame.as_ref().unwrap();
    assert!(frame.rect_of("Review routine name").is_some());
    assert!(frame.rect_of("Waiting actions").is_none());
    assert!(v.controls.is_empty());
    pages.drive(&mut v);
    assert_eq!(v.id(), Some(result(1).id()));
    assert!(v.advancing_frame.is_none());
    assert!(v.activate(Action::Menu(uuid(2))));
    render(&mut v, Lang::En);
    assert!(v.activate(choice));
    assert!(v.menu.is_none() && v.seek.is_none());
    assert_eq!(v.id(), Some(result(1).id()));
}

#[test]
fn done_and_next_hold_the_painted_card_without_replaying_actions() {
    let _theme = crate::tests::lock_theme();
    for done in [false, true] {
        let mut pages = Pages::new(vec![result(1), result(2)]);
        let mut v = view(2);
        v.floating = true;
        v.activate(Action::View(result(1).id()));
        pages.drive(&mut v);
        render(&mut v, Lang::En);
        if done {
            let request = v.request_action(Action::Done).unwrap();
            v.pending = Some(request.clone());
            v.reset_controls();
            assert!(v.advancing_frame.is_some());
            v.receive(Reply::Receipt(v.scope, request, Ok(())));
            pages.items.remove(0);
            pages.version.assign_summary_rev += 1;
            pages.publish(&mut v);
        } else {
            assert!(v.activate(Action::Next));
        }
        assert!(v.advancing_frame.is_some());
        v.paint(&mut Scene::new(), Affine::IDENTITY, Lang::En);
        assert!(v.frame.is_none() && v.controls().is_empty());
        assert!(!v.activate(Action::Next));
        assert!(!v.activate(Action::Done));
        pages.drive(&mut v);
        assert!(v.advancing_frame.is_none());
        assert_eq!(v.id(), Some(result(2).id()));
        render(&mut v, Lang::En);
        assert!(v.frame.is_some());
        assert!(v.activate(Action::Next));
        assert!(v.advancing_frame.is_some());
        pages.drive(&mut v);
        assert!(v.current.is_none() && v.advancing_frame.is_none());
        render(&mut v, Lang::En);
    }
}

#[test]
fn reopening_the_inbox_reads_the_same_filtered_card_and_preserves_the_pager() {
    let _theme = crate::tests::lock_theme();
    let pages = Pages::new(vec![result(1), result(2), result(3)]);
    let mut v = view(3);
    assert!(v.activate(Action::View(result(1).id())));
    pages.drive(&mut v);
    assert!(v.activate(Action::NextCard));
    pages.drive(&mut v);
    let bookmark = v.bookmark();
    let mut reopened = QueueView::new(scope(), Default::default(), bookmark.open());
    reopened.restore_bookmark(bookmark);
    assert!(reopened.current.is_none() && reopened.pending.is_none());
    pages.publish(&mut reopened);
    pages.drive(&mut reopened);
    assert_eq!(reopened.root, None);
    assert_eq!(reopened.filter, Some(Filter::ListedBot(uuid(2))));
    assert_eq!(reopened.id(), Some(result(2).id()));
    assert!(reopened.activate(Action::PreviousCard));
    pages.drive(&mut reopened);
    assert_eq!(reopened.id(), Some(result(1).id()));
    assert!(reopened.back_in_inbox());
    assert!(reopened.filter.is_none() && reopened.current.is_none());
}

#[test]
fn card_pager_revisits_a_card_and_preserves_its_reply() {
    let _theme = crate::tests::lock_theme();
    let pages = Pages::new(vec![result(1), result(2), result(3)]);
    let mut v = view(3);
    v.set_viewport(700., 700.);
    v.activate(Action::View(result(1).id()));
    pages.drive(&mut v);
    render(&mut v, Lang::En);
    assert!(
        v.controls()
            .iter()
            .any(|(_, label, _, _)| label == "Back to Inbox")
    );
    type_answer(&mut v, "Draft one");
    assert!(v.activate(Action::NextCard));
    pages.drive(&mut v);
    assert_eq!(v.id(), Some(result(2).id()));
    assert!(v.activate(Action::PreviousCard));
    pages.drive(&mut v);
    assert_eq!(v.id(), Some(result(1).id()));
    assert_eq!(v.draft().text(), "Draft one");
}
