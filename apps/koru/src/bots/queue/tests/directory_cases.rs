// SPDX-License-Identifier: MPL-2.0
use super::*;
use threads::{Page, Row, State, Tab};

fn thread_row(n: u128) -> Row {
    Row {
        thread: uuid(100 + n),
        bot: (n != 3).then_some(uuid(1)),
        room: n == 3,
        kind: if n == 3 { "room" } else { "chat" }.into(),
        title: format!("Weekly research {n}"),
        activity_ms: 10000 - n as i64,
        state: State::Quiet,
        result_count: 0,
        origin: None,
        page_name: None,
        newest_reply: None,
    }
}

fn page(rev: u64, ids: impl IntoIterator<Item = u128>, next: bool) -> Page {
    let items: Vec<_> = ids.into_iter().map(thread_row).collect();
    let stamp = stamp(rev);
    let selection = uuid(1234);
    let cursor = next.then(|| {
        let r = items.last().unwrap();
        threads::Cursor {
            stamp,
            selection,
            thread: r.thread,
            activity_ms: r.activity_ms,
        }
    });
    Page {
        stamp,
        selection,
        in_progress: 0,
        total: if next { 51 } else { items.len() as u64 },
        items,
        next: cursor,
    }
}

fn progress(v: &mut QueueView, rev: u64, n: u64) {
    let snapshot = Arc::get_mut(v.snapshot.as_mut().unwrap()).unwrap();
    snapshot.waiting.as_mut().unwrap().stamp = stamp(rev);
    let mut p = page(rev, 1..=n as u128, false);
    for row in &mut p.items {
        row.state = State::Working;
    }
    p.in_progress = n;
    snapshot.progress = Some(p);
}

fn deliver(v: &mut QueueView, job: Job, page: Page) {
    let Job::Threads(scope, epoch, stamp, ask) = job else {
        panic!("wrong reader")
    };
    assert_eq!(ask.workspace, v.scope.workspace);
    assert!(!ask.include_global);
    v.receive(Reply::Threads(scope, epoch, stamp, Ok(page)));
}

impl QueueView {
    // Supply the Hub's shared first page. Keep the real scope, viewport,
    // controls, sessions and navigation epoch of the compact window.
    pub(crate) fn compact_progress_fixture(&mut self, bot: &koru_ai_core::bots::Bot, row: &Row) {
        assert!(self.visible && self.scope.workspace == bot.home_workspace);
        assert_eq!(row.bot, Some(bot.id.as_uuid()));
        let mut snapshot = view(0).snapshot.unwrap();
        Arc::get_mut(&mut snapshot).unwrap().bots = vec![bot.clone()];
        self.snapshot = Some(snapshot);
        let busy = row.state == State::Working;
        progress(self, if busy { 1 } else { 2 }, u64::from(busy));
        let s = Arc::get_mut(self.snapshot.as_mut().unwrap()).unwrap();
        if busy {
            s.progress.as_mut().unwrap().items[0] = row.clone();
        }
        self.rows = s.waiting.clone();
        self.rebase_directory();
        self.invalidate_read();
        if self.directory.is_some() {
            assert!(self.directory_job().is_none(), "the first page is shared");
        }
    }

    pub(crate) fn compact_all_fixture(&mut self, row: &Row, search: &str) {
        let read = self.directory_job().unwrap();
        assert!(matches!(&read, Job::Threads(_, _, _, ask)
            if ask.tab == Tab::All && ask.search == search && ask.cursor.is_none()));
        let mut all = page(2, [1, 3], false);
        all.items[0] = row.clone();
        all.items[1].title = "Planning room".into();
        if !search.is_empty() {
            all.items.retain(|r| r.title.contains(search));
            all.total = all.items.len() as u64;
        }
        deliver(self, read, all);
    }
}

#[test]
fn empty_queue_centers_the_success_mark_title_and_both_actions() {
    let _theme = crate::tests::lock_theme();
    let mut v = view(0);
    progress(&mut v, 1, 0);
    Arc::get_mut(v.snapshot.as_mut().unwrap())
        .unwrap()
        .features
        .history = true;
    for lang in Lang::ALL {
        for (width, height) in [(318., 380.), (1000., 720.)] {
            v.set_viewport(width, height);
            render(&mut v, lang);
            let frame = v.frame.as_ref().unwrap();
            let mark = frame.rect_of("Caught up").unwrap();
            let title = frame.rect_of("Empty queue title").unwrap();
            assert!((mark.centre().0 - width / 2.).abs() <= 1., "{mark:?}");
            assert!((title.centre().0 - width / 2.).abs() <= 1., "{title:?}");
            let back = frame.node(v.key_for(Action::Return)).unwrap().rect;
            let history = frame.node(v.key_for(Action::ViewHistory)).unwrap().rect;
            assert!(mark.y < title.y && title.y < back.y);
            if width > 600. {
                let left = back.x.min(history.x);
                let right = (back.x + back.w).max(history.x + history.w);
                assert!((left + right - width).abs() <= 2., "{back:?} {history:?}");
                assert!((title.centre().1 - height / 2.).abs() < 80.);
            }
        }
    }
}

#[test]
fn no_threads_capability_keeps_only_the_queue_then_tabs_stand_even_at_zero() {
    let _theme = crate::tests::lock_theme();
    let mut v = view(0);
    render(&mut v, Lang::En);
    assert!(v.controls.iter().all(|(_, a)| !matches!(a, Action::Tab(_))));
    assert!(!v.activate(Action::Tab(Some(Tab::All))));
    progress(&mut v, 1, 3);
    for lang in Lang::ALL {
        for width in [318., 740.] {
            v.set_viewport(width, 720.);
            render(&mut v, lang);
            let tabs = v
                .controls
                .iter()
                .filter_map(|(_, a)| {
                    if let Action::Tab(t) = *a {
                        Some(t)
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>();
            assert_eq!(tabs, [None, Some(Tab::InProgress), Some(Tab::All)]);
        }
    }
    assert!(v.activate(Action::Tab(Some(Tab::InProgress))));
    assert!(v.directory_job().is_none(), "reuse shared first page");
    render(&mut v, Lang::En);
    assert_eq!(
        v.controls
            .iter()
            .filter(|(_, a)| matches!(a, Action::Conversation(_)))
            .count(),
        3
    );
    let old = v
        .controls
        .iter()
        .find(|(_, a)| *a == Action::Conversation(uuid(101)))
        .map(|(k, _)| *k)
        .unwrap();
    progress(&mut v, 2, 0);
    v.rebase_directory();
    v.invalidate_read();
    assert!(v.directory_job().is_none());
    render(&mut v, Lang::En);
    assert!(!v.controls.iter().any(|(k, _)| *k == old));
    assert!(!v.activate(Action::Conversation(uuid(101))));
    assert!(v.activate(Action::Tab(Some(Tab::All))));
    let first = v.directory_job().unwrap();
    deliver(&mut v, first, page(2, [1, 2, 3], false));
    render(&mut v, Lang::En);
    assert!(v.activate(Action::Conversation(uuid(101))));
    assert!(matches!(v.take_target(),Some(Target::Thread(_,id)) if id.as_uuid()==uuid(101)));
    assert!(v.activate(Action::Conversation(uuid(103))));
    assert!(matches!(v.take_target(),Some(Target::Room(id)) if id.as_uuid()==uuid(103)));
    let snapshot = Arc::get_mut(v.snapshot.as_mut().unwrap()).unwrap();
    snapshot.progress = None;
    v.rebase_directory();
    v.invalidate_read();
    assert!(v.directory.is_none() && v.inputs.is_empty());
    assert!(v.directory_job().is_none());
}

#[test]
fn thread_51_and_a_visible_reply_move_once_in_both_windows_even_with_title_search() {
    let _theme = crate::tests::lock_theme();
    for search in ["", "Weekly"] {
        let mut windows = [view(6), view(6)];
        let late=windows.each_mut().map(|v|{
            progress(v,1,1);
            assert!(v.activate(Action::Tab(Some(Tab::All))));
            if !search.is_empty(){
                v.inputs[0].borrow_mut().set_text(&mut v.engine,search);
                v.input_changed(0);
            }
            let read=v.directory_job().unwrap();
            assert!(matches!(&read, Job::Threads(_,_,_,a) if a.search==search && a.cursor.is_none()));
            deliver(v,read,page(1,1..=50,true));
            render(v,Lang::En);
            assert!(v.activate(Action::MoreThreads));
            let held=v.directory_job().unwrap();
            assert!(matches!(&held,Job::Threads(_,_,_,a) if a.search==search && a.cursor.unwrap().thread==uuid(150)));
            held
        });
        for (v, old) in windows.iter_mut().zip(late) {
            progress(v, 2, 0);
            v.rebase_directory();
            v.invalidate_read();
            let mut stale = page(1, [51], false);
            stale.total = 51;
            deliver(v, old, stale);
            assert!(
                v.directory.as_ref().unwrap().page.is_none(),
                "late page was retired"
            );
            let top = v.directory_job().unwrap();
            assert!(
                matches!(&top, Job::Threads(_,_,_,a) if a.search==search && a.cursor.is_none())
            );
            let mut first = page(2, std::iter::once(51).chain(1..=49), true);
            first.items[0].activity_ms = 10001;
            deliver(v, top, first);
            render(v, Lang::En);
            let ids = |v: &QueueView| {
                v.controls
                    .iter()
                    .filter_map(|(_, a)| {
                        if let Action::Conversation(id) = a {
                            Some(*id)
                        } else {
                            None
                        }
                    })
                    .collect::<Vec<_>>()
            };
            let visible = ids(v);
            assert_eq!(visible[0], uuid(151));
            assert_eq!(visible.iter().filter(|&&id| id == uuid(103)).count(), 1);
            assert_eq!(visible.iter().filter(|&&id| id == uuid(151)).count(), 1);
            if !v.dirty {
                assert!(v.activate(Action::MoreThreads));
            }
            let next = v.directory_job().unwrap();
            let mut tail = page(2, [50], false);
            tail.total = 51;
            deliver(v, next, tail);
            render(v, Lang::En);
            assert_eq!(ids(v).into_iter().collect::<HashSet<_>>().len(), 51);
            progress(v, 3, 0);
            v.rebase_directory();
            v.invalidate_read();
            let read = v.directory_job().unwrap();
            let mut top = page(
                3,
                [13, 51].into_iter().chain((1..=49).filter(|i| *i != 13)),
                true,
            );
            top.items[0].activity_ms = 10002;
            deliver(v, read, top);
            assert!(v.dirty, "refill previous cut");
            let more = v.directory_job().unwrap();
            let mut tail = page(3, [50], false);
            tail.total = 51;
            deliver(v, more, tail);
            render(v, Lang::En);
            let ordered = ids(v);
            assert_eq!(ordered[0], uuid(113));
            assert_eq!(ordered.len(), 51);
            assert_eq!(ordered.iter().collect::<HashSet<_>>().len(), 51);
            assert!(v.activate(Action::Conversation(uuid(113))));
            render(v, Lang::En);
            assert_eq!(ids(v), ordered, "open must not reorder");
            progress(v, 4, 0);
            v.rebase_directory();
            v.invalidate_read();
            let read = v.directory_job().unwrap();
            let mut renamed = page(
                4,
                [13, 51].into_iter().chain((1..=49).filter(|i| *i != 13)),
                true,
            );
            renamed.items[2].title = "Weekly renamed".into();
            deliver(v, read, renamed);
            render(v, Lang::En);
            assert_eq!(&ids(v)[..], &ordered[..50], "rename must not reorder");
        }
    }
}

#[test]
fn switching_search_while_an_answer_is_outstanding_retires_its_rows() {
    let _theme = crate::tests::lock_theme();
    let mut v = view(0);
    progress(&mut v, 1, 0);
    assert!(v.activate(Action::Tab(Some(Tab::All))));
    let held = v.directory_job().unwrap();
    render(&mut v, Lang::En);
    let field = v
        .controls()
        .into_iter()
        .find(|(id, _, _, _)| v.field_value(*id).is_some())
        .unwrap()
        .0;
    assert!(v.set_value(field, "研究"));
    deliver(&mut v, held, page(1, [1], false));
    let Job::Threads(_, _, _, ask) = v.directory_job().unwrap() else {
        panic!("search")
    };
    assert_eq!(ask.search, "研究");
    assert!(!v.activate(Action::Conversation(uuid(101))));
    assert!(v.activate(Action::Tab(None)));
    assert!(!v.set_value(field, "old"));
    assert!(v.inputs.is_empty());
}
