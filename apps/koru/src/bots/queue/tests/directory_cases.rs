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

#[test]
fn standalone_search_coalesces_typing_and_discards_late_pages() {
    let (tx, jobs) = std::sync::mpsc::sync_channel(1);
    let (replies, rx) = std::sync::mpsc::channel();
    let mut reader = ChatSearchReader::with_worker(scope(), Some(Worker { tx, rx }));
    let current = Some(stamp(1));
    assert!(reader.update(current, "t", false));
    let Job::Threads(home, first, s, initial) = jobs.try_recv().unwrap() else {
        panic!()
    };
    assert_eq!(initial.search, "t");
    assert!(reader.update(current, "tr", false));
    assert!(reader.update(current, "tres", false));
    assert!(jobs.try_recv().is_err());
    replies
        .send(Reply::Threads(home, first, s, Ok(page(1, [1], false))))
        .unwrap();
    reader.update(current, "tres", false);
    assert!(reader.page.is_none() && reader.reading());
    let Job::Threads(home, latest, s, query) = jobs.try_recv().unwrap() else {
        panic!()
    };
    assert_eq!(query.search, "tres");
    assert_ne!(first, latest);
    replies
        .send(Reply::Threads(home, latest, s, Ok(page(1, [2], false))))
        .unwrap();
    assert!(reader.update(current, "tres", false));
    assert_eq!(
        reader.page.as_ref().unwrap().items[0].thread,
        thread_row(2).thread
    );
    assert!(!reader.reading());
    assert!(reader.update(current, "tres news", false));
    assert!(reader.page.is_none());
    assert_eq!(
        reader.visible_page().unwrap().items[0].thread,
        thread_row(2).thread
    );
    assert!(reader.update(None, "tres", false));
    assert!(reader.visible_page().is_none());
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
    v.rebase_directory();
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
fn clearing_a_scrolled_group_keeps_the_list_in_place_until_the_new_page_arrives() {
    let _theme = crate::tests::lock_theme();
    let mut v = view(9);
    progress(&mut v, 1, 0);
    let job = v.directory_job().unwrap();
    deliver(&mut v, job, page(1, 1..=24, false));
    v.scroll = 64.;
    render(&mut v, Lang::En);
    let position = |v: &QueueView| {
        let key = v.key_for(Action::Conversation(uuid(103)));
        v.frame.as_ref().unwrap().node(key).unwrap().rect.y
    };
    let original = position(&v);
    let clear = Clear {
        bot: uuid(2),
        routine: Some(uuid(35)),
        count: 9,
        boundary: Boundary::Sequence(9),
        pause: None,
    };
    let (tx, jobs) = std::sync::mpsc::sync_channel(1);
    let (_replies, rx) = std::sync::mpsc::channel();
    v.worker = Some(Worker { tx, rx });
    assert!(v.activate(Action::More(result(1).id())));
    assert!(v.activate(Action::Clear(clear)));
    assert!(v.activate(Action::Confirm));
    let Job::Write(scope, pending) = jobs.try_recv().unwrap() else {
        panic!()
    };
    render(&mut v, Lang::En);
    assert_eq!(position(&v), original);
    v.receive(Reply::Receipt(scope, pending, Ok(())));
    render(&mut v, Lang::En);
    assert_eq!(position(&v), original);
    progress(&mut v, 2, 0);
    v.invalidate_read();
    render(&mut v, Lang::En);
    assert_eq!(position(&v), original);
    assert!(v.directory_row(uuid(103)).is_none());
    let job = v.directory_job().unwrap();
    deliver(&mut v, job, page(2, [4], false));
    render(&mut v, Lang::En);
    assert!(
        !v.controls
            .iter()
            .any(|(_, a)| *a == Action::Conversation(uuid(103)))
    );
}

#[test]
fn clear_status_is_only_for_a_loaded_unfiltered_inbox_with_other_threads() {
    let _theme = crate::tests::lock_theme();
    let mut v = view(0);
    progress(&mut v, 1, 0);
    let status = |v: &QueueView| v.frame.as_ref().unwrap().rect_of("Inbox clear status");
    render(&mut v, Lang::En);
    assert!(status(&v).is_none());
    let job = v.directory_job().unwrap();
    deliver(&mut v, job, page(1, [2], false));
    render(&mut v, Lang::En);
    let y = status(&v).unwrap().y;
    let hint = v
        .frame
        .as_ref()
        .unwrap()
        .rect_of("Inbox clear hint")
        .expect("Inbox clear hint explains what appears in Inbox");
    assert!(y < hint.y);
    assert!(
        hint.y
            < v.frame
                .as_ref()
                .unwrap()
                .node(v.key_for(Action::Conversation(uuid(102))))
                .unwrap()
                .rect
                .y
    );
    v.search.borrow_mut().set_text(&mut v.engine, "Weekly");
    render(&mut v, Lang::En);
    assert!(status(&v).is_none());
    assert!(
        v.frame
            .as_ref()
            .unwrap()
            .rect_of("Inbox clear hint")
            .is_none()
    );
}

#[test]
fn empty_queue_centers_the_success_mark_and_keeps_the_date_in_the_header() {
    let _theme = crate::tests::lock_theme();
    let mut v = view(0);
    progress(&mut v, 1, 0);
    let job = v.directory_job().unwrap();
    deliver(&mut v, job, page(1, [], false));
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
            let desc = frame
                .rect_of("Empty queue description")
                .expect("empty queue explains what Inbox is for");
            assert!((mark.centre().0 - width / 2.).abs() <= 1., "{mark:?}");
            assert!((title.centre().0 - width / 2.).abs() <= 1., "{title:?}");
            assert!((desc.centre().0 - width / 2.).abs() <= 1., "{desc:?}");
            let back = frame.node(v.key_for(Action::Return)).unwrap().rect;
            let history = frame.node(v.key_for(Action::ViewHistory)).unwrap().rect;
            assert!(mark.y < title.y && title.y < desc.y && desc.y < back.y);
            if width > 600. {
                assert!(history.y < mark.y);
                assert!((back.centre().0 - width / 2.).abs() <= 2.);
                assert!((title.centre().1 - height / 2.).abs() < 80.);
            }
        }
    }
}

#[test]
fn workspace_shows_waiting_active_and_quiet_once_in_reading_order() {
    let _theme = crate::tests::lock_theme();
    let mut v = view(6);
    assert!(v.directory_job().is_none());
    progress(&mut v, 1, 1);
    let job = v.directory_job().unwrap();
    assert!(matches!(&job,Job::Threads(_,_,_,ask) if ask.tab == Tab::All));
    let mut all = page(1, [1, 2, 3, 4], false);
    all.items[0].state = State::Working;
    all.items[3].thread = result(1).card.address.thread;
    deliver(&mut v, job, all);
    for lang in Lang::ALL {
        for width in [318., 1080.] {
            v.set_viewport(width, 720.);
            render(&mut v, lang);
            let frame = v.frame.as_ref().unwrap();
            let pos = |a| frame.node(v.key_for(a)).unwrap().rect.y;
            assert!(pos(Action::Start) < pos(Action::View(result(1).id())));
            assert!(pos(Action::View(result(1).id())) < pos(Action::Conversation(uuid(101))));
            assert!(pos(Action::Conversation(uuid(101))) < pos(Action::Conversation(uuid(102))));
            assert_eq!(
                v.controls
                    .iter()
                    .filter(|(_, a)| matches!(a, Action::Conversation(_)))
                    .count(),
                3
            );
            assert!(
                !v.controls
                    .iter()
                    .any(|(_, a)| matches!(a, Action::Filter(_)))
            );
            assert!(
                frame
                    .node(v.key_for(Action::More(result(1).id())))
                    .is_some()
            );
        }
    }
    render(&mut v, Lang::En);
    assert!(
        v.controls()
            .iter()
            .any(|(_, name, _, _)| name == "Review 6")
    );
    assert!(v.at_inbox_root() && !v.back_in_inbox());
    let result = Action::View(result(1).id());
    let bounds =
        |v: &QueueView, a: Action| v.frame.as_ref().unwrap().node(v.key_for(a)).unwrap().rect;
    let row = bounds(&v, result);
    let review = bounds(&v, Action::Start);
    let active = bounds(&v, Action::Conversation(uuid(101)));
    assert_eq!(row.x, active.x);
    assert_eq!(row.x + row.w, active.x + active.w);
    assert_eq!(row.x + row.w, review.x + review.w);
    v.hot = Some(result);
    render(&mut v, Lang::En);
    assert_eq!(bounds(&v, result), row);
}

#[test]
fn result_and_menu_share_one_background_with_separate_hit_targets() {
    use koru_draw::theme::Surface;
    let _theme = crate::tests::lock_theme();
    let mut v = view(6);
    progress(&mut v, 1, 0);
    let id = result(1).id();
    let open = Action::View(id);
    let menu = Action::More(id);
    for lang in [Lang::En, Lang::Ar] {
        for hot in [None, Some(open), Some(menu)] {
            v.hot = hot;
            render(&mut v, lang);
            let frame = v.frame.as_ref().unwrap();
            let item = frame.node(v.key_for(open)).unwrap();
            let dots = frame.node(v.key_for(menu)).unwrap();
            assert_eq!(item.parent, dots.parent);
            let row = &frame.nodes[item.parent.unwrap()];
            assert_eq!(row.look.bg, hot.map(|_| Surface::Hover));
            for (target, action) in [(item, open), (dots, menu)] {
                assert_eq!(target.look.bg, None);
                assert_eq!(target.hit_key, Some(v.key_for(action)));
            }
        }
    }
}

#[test]
fn a_stale_directory_waits_for_the_hub_without_blocking_review() {
    let _theme = crate::tests::lock_theme();
    let mut v = view(3);
    progress(&mut v, 1, 0);
    let read = v.directory_job().unwrap();
    deliver(&mut v, read, page(2, [3], false));
    assert!(v.directory_job().is_none());
    assert!(v.activate(Action::Start));
    assert!(v.directory_job().is_none());
    let service = Pages::new(vec![result(1), result(2), result(3)]);
    service.drive(&mut v);
    assert_eq!(v.id(), Some(result(1).id()));
    assert!(v.activate(Action::Back));
    assert_eq!(v.focus, Some(Action::Start));
    progress(&mut v, 2, 0);
    assert!(v.directory_job().is_some());
}

#[test]
fn history_is_reachable_when_only_conversations_remain() {
    let _theme = crate::tests::lock_theme();
    let mut v = view(0);
    progress(&mut v, 1, 0);
    Arc::get_mut(v.snapshot.as_mut().unwrap())
        .unwrap()
        .features
        .history = true;
    let job = v.directory_job().unwrap();
    deliver(&mut v, job, page(1, [2], false));
    render(&mut v, Lang::En);
    assert!(v.controls.iter().any(|(_, a)| *a == Action::ViewHistory));
    assert!(v.activate(Action::ViewHistory));
    assert!(v.back_in_inbox());
    assert!(v.at_inbox_root() && v.directory_row(uuid(102)).is_some());
}

#[test]
fn no_premature_empty_state_while_the_directory_loads() {
    let _theme = crate::tests::lock_theme();
    let mut v = view(0);
    progress(&mut v, 1, 0);
    render(&mut v, Lang::En);
    assert!(v.frame.as_ref().unwrap().rect_of("Caught up").is_none());
    progress(&mut v, 2, 1);
    render(&mut v, Lang::En);
    assert!(
        v.frame
            .as_ref()
            .unwrap()
            .node(v.key_for(Action::Conversation(uuid(101))))
            .is_some()
    );
    assert!(v.frame.as_ref().unwrap().rect_of("Caught up").is_none());
    Arc::get_mut(v.snapshot.as_mut().unwrap()).unwrap().progress = None;
    v.rebase_directory();
    assert!(v.directory_job().is_none() && v.directory.is_none());
}

#[test]
fn thread_51_and_a_visible_reply_move_once_in_both_windows_even_with_title_search() {
    let _theme = crate::tests::lock_theme();
    for search in ["", "Weekly"] {
        let mut windows = [view(6), view(6)];
        let late=windows.each_mut().map(|v|{
            progress(v,1,0);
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
            if v.directory_job().is_none() {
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
            assert!(v.directory_job().is_some(), "refill previous cut");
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
fn search_filters_all_sections_and_clear_restores_the_active_snapshot() {
    let _theme = crate::tests::lock_theme();
    let mut v = view(3);
    progress(&mut v, 1, 1);
    render(&mut v, Lang::En);
    let field = v
        .controls()
        .into_iter()
        .find(|(_, name, _, _)| name == "Search Inbox")
        .unwrap()
        .0;
    assert!(v.set_value(field, "Weekly"));
    assert_eq!(total(v.rows.as_ref().unwrap().total), 0);
    let job = v.directory_job().unwrap();
    assert!(matches!(&job,Job::Threads(_,_,_,ask) if ask.search=="Weekly"));
    let mut hits = page(1, [2, 3], false);
    hits.items[0].state = State::Working;
    deliver(&mut v, job, hits);
    render(&mut v, Lang::En);
    let present = |a| v.controls.iter().any(|(_, x)| *x == a);
    assert!(!present(Action::Start) && !present(Action::Conversation(uuid(101))));
    assert!(present(Action::Conversation(uuid(102))) && present(Action::Conversation(uuid(103))));
    let clear = v
        .controls()
        .into_iter()
        .find(|(_, name, _, _)| name == "Clear search")
        .unwrap()
        .0;
    assert!(v.accessible_action(clear, accesskit::Action::Click));
    assert_eq!(v.focus, Some(Action::Input(0)));
    assert!(v.search.borrow().raw_text().is_empty());
    assert_eq!(total(v.rows.as_ref().unwrap().total), 3);
    assert!(v.directory_row(uuid(101)).is_some() && v.directory_row(uuid(102)).is_none());
}

#[test]
fn card_drafts_never_replace_search_or_the_selected_bot() {
    let _theme = crate::tests::lock_theme();
    let mut v = view(3);
    progress(&mut v, 1, 0);
    let chip = Action::Filter(Some(Filter::ListedBot(uuid(2))));
    assert!(v.activate(chip));
    render(&mut v, Lang::En);
    let field = v
        .controls()
        .into_iter()
        .find(|(_, name, _, _)| name == "Search Inbox")
        .unwrap()
        .0;
    assert!(v.set_value(field, "unrelated"));
    render(&mut v, Lang::En);
    assert_eq!(total(v.rows.as_ref().unwrap().total), 0);
    assert!(v.frame.as_ref().unwrap().rect_of("Caught up").is_none());
    assert!(!v.controls.iter().any(|(_, a)| *a == Action::Start));
    assert!(v.set_value(field, "GroWth"));
    assert_eq!(total(v.rows.as_ref().unwrap().total), 3);
    assert_eq!(v.filter, Some(Filter::ListedBot(uuid(2))));
    assert!(v.activate(Action::Start));
    let pages = Pages::new(vec![result(1), result(2), result(3)]);
    pages.drive(&mut v);
    assert_eq!(v.id(), Some(result(1).id()));
    type_answer(&mut v, "draft");
    assert!(v.activate(Action::Back));
    assert_eq!(v.inputs[0].borrow().raw_text(), "GroWth");
    assert_eq!(v.focus, Some(Action::Start));
    assert_eq!(v.filter, Some(Filter::ListedBot(uuid(2))));
}

#[test]
fn review_search_counts_and_opens_matches_beyond_the_first_page() {
    let _theme = crate::tests::lock_theme();
    let mut items: Vec<_> = (1..=202).map(result).collect();
    for (i, opened) in items.iter_mut().enumerate() {
        opened.card.address.routine = Some(uuid(3000 + i as u128));
    }
    items[200].card.item.name = "Weekly report".into();
    let pages = Pages::new(items);
    let mut v = view(202);
    pages.publish(&mut v);
    v.inputs[0].borrow_mut().set_text(&mut v.engine, "weekly");
    v.input_changed(0);
    pages.drive(&mut v);
    assert_eq!(total(v.rows.as_ref().unwrap().total), 1);
    assert!(v.activate(Action::Start));
    pages.drive(&mut v);
    assert_eq!(v.id(), Some(result(201).id()));
    assert!(v.activate(Action::Next));
    pages.drive(&mut v);
    assert!(v.ended && v.current.is_none());
}

#[test]
fn switching_search_while_an_answer_is_outstanding_retires_its_rows() {
    let _theme = crate::tests::lock_theme();
    let mut v = view(0);
    progress(&mut v, 1, 0);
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
    assert!(v.activate(Action::ClearSearch));
    assert!(v.inputs[0].borrow().raw_text().is_empty());
    render(&mut v, Lang::En);
    assert!(v.controls.iter().any(|(_, a)| *a == Action::Input(0)));
}
