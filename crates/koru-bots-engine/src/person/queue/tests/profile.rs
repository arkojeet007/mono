// SPDX-License-Identifier: MPL-2.0
//! Synthetic schema-10 rows only. There is no command for changing scope.
use super::*;
use crate::person::{self, Lifecycle, ProfileWorkspaces, Query, read};
use koru_ai_core::bots::threads as model;

fn proof(workspace: WorkspaceId, home: WorkspaceId) -> ProfileWorkspaces {
    ProfileWorkspaces {
        workspace: workspace.as_uuid(),
        profile: Uuid::new_v4(),
        homes: vec![workspace.as_uuid(), home.as_uuid()],
    }
}

fn global(f: &Fixture) {
    f.db.connection
        .execute(
            "UPDATE bots SET scope='profile' WHERE id=?1",
            [f.bot.to_string()],
        )
        .unwrap();
}

fn query(
    f: &Fixture,
    proof: Option<&ProfileWorkspaces>,
    request: Query,
) -> Result<serde_json::Value, Error> {
    read::query_at(&f.db, &f.who, request, Uuid::nil(), proof)
}

fn list(
    f: &Fixture,
    workspace: WorkspaceId,
    proof: Option<&ProfileWorkspaces>,
) -> Vec<person::Bot> {
    let page = query(
        f,
        proof,
        Query::Bots {
            workspace: workspace.as_uuid(),
            after: None,
            lifecycle: Lifecycle::Active,
        },
    )
    .unwrap();
    serde_json::from_value(page["items"].clone()).unwrap()
}

#[test]
fn profile_roster_counts_cards_activity_and_threads_agree_for_each_workspace() {
    let mut f = Fixture::new();
    let home = workspace(&f);
    let here = WorkspaceId::new();
    let other = WorkspaceId::new();
    let same = proof(here, home);
    let foreign = proof(other, WorkspaceId::new());
    let thread = side(&f);
    let (q, answer) = outcomes::pending_answer(&f, None);
    turns(&f, thread, 2, true);
    let trash = side(&f);
    for chat in [thread, trash] {
        crate::configuration::seed(&f.db.connection, f.bot, chat).unwrap();
    }
    f.db.connection
        .execute(
            "UPDATE threads SET lifecycle='trashed' WHERE id=?1",
            [trash.to_string()],
        )
        .unwrap();

    let check = |ws: WorkspaceId, access: Option<&ProfileWorkspaces>, allowed: bool| {
        let include_global = access.is_some();
        let roster = list(&f, ws, access);
        assert_eq!(roster.len(), usize::from(allowed));
        if let Some(bot) = roster.first() {
            let summary = bot.summary.as_ref().unwrap();
            assert_eq!(bot.definition.access.workspace, home);
            assert_eq!((summary.open_requests, summary.failed_starts), (1, 1));
        }
        let activity = query(
            &f,
            access,
            Query::Activity {
                workspace: ws.as_uuid(),
                after: None,
            },
        )
        .unwrap();
        assert_eq!(
            activity["items"].as_array().unwrap().len(),
            if allowed { 2 } else { 0 }
        );
        let trashed = query(
            &f,
            access,
            Query::TrashedConversations {
                workspace: ws.as_uuid(),
                after: None,
                limit: 10,
            },
        )
        .unwrap();
        assert_eq!(
            trashed["items"].as_array().unwrap().len(),
            usize::from(allowed)
        );
        let waiting = Waiting {
            include_global,
            workspace: ws,
            filter: None,
            cursor: None,
        };
        let rows: Rows =
            serde_json::from_value(query(&f, access, Query::Waiting(waiting)).unwrap()).unwrap();
        assert_eq!(rows.total.to_answer, if allowed { 2 } else { 0 });
        assert_eq!(rows.rows.len() as u64, rows.total.to_answer);
        assert_eq!(rows.stamp.membership.is_some(), include_global);
        let cards = query(
            &f,
            access,
            Query::WaitingCards(WaitingCards {
                workspace: ws,
                include_global,
                start: Some(CardId::Question(q)),
                ..card_page(&f)
            }),
        );
        let marks = query(
            &f,
            access,
            Query::Marks(Marks {
                workspace: ws,
                include_global,
                groups: vec![Some(f.bot)],
                cursor: None,
            }),
        );
        let all = query(
            &f,
            access,
            Query::WorkspaceThreads(model::Threads {
                workspace: ws,
                include_global,
                tab: model::Tab::All,
                search: String::new(),
                cursor: None,
            }),
        )
        .unwrap();
        assert_eq!(all["total"], if allowed { 2 } else { 0 });
        let ranked = query(
            &f,
            access,
            Query::RankedConversations {
                bot: f.bot,
                limit: 30,
                view: model::View {
                    workspace: ws,
                    include_global,
                    filter: model::Filter::All,
                    search: String::new(),
                    cursor: None,
                },
            },
        );
        let summaries = query(
            &f,
            access,
            Query::ThreadSummaries {
                workspace: ws,
                targets: vec![crate::references::ReferenceTarget::Conversation {
                    thread: koru_ai_core::ChatId::from_uuid(thread),
                }],
            },
        );
        if allowed {
            assert!(!cards.unwrap()["cards"].as_array().unwrap().is_empty());
            assert_eq!(marks.unwrap()["marks"].as_array().unwrap().len(), 2);
            assert_eq!(ranked.unwrap()["view"]["total"], 2);
            assert_eq!(summaries.unwrap()["items"].as_array().unwrap().len(), 1);
        } else {
            for read in [cards, marks, ranked, summaries] {
                assert_eq!(read.err(), Some(Error::NotAllowed));
            }
        }
    };
    check(home, None, true);
    check(here, Some(&same), false);
    assert_eq!(
        list(&f, home, None)[0].summary.as_ref().unwrap().scope,
        koru_ai_core::bots::BotScope::Workspace
    );
    global(&f);
    check(home, None, true);
    check(here, None, false);
    check(here, Some(&same), true);
    check(other, Some(&foreign), false);
    assert_eq!(
        list(&f, here, Some(&same))[0]
            .summary
            .as_ref()
            .unwrap()
            .scope,
        koru_ai_core::bots::BotScope::Profile
    );
    // Use the real answer transaction so the turn and question settle together.
    f.db.answer_question(
        &f.who,
        Uuid::new_v4(),
        q,
        &answer,
        &mut Default::default(),
        10,
    )
    .unwrap();
    for (ws, access, visible) in [
        (home, None, true),
        (here, Some(&same), true),
        (here, None, false),
        (other, Some(&foreign), false),
    ] {
        let roster = list(&f, ws, access);
        assert_eq!(roster.len(), usize::from(visible));
        if let Some(bot) = roster.first() {
            let summary = bot.summary.as_ref().unwrap();
            assert_eq!((summary.open_requests, summary.failed_starts), (0, 1));
        }
        let waiting = Query::Waiting(Waiting {
            workspace: ws,
            include_global: access.is_some(),
            ..request(&f)
        });
        let rows: Rows = serde_json::from_value(query(&f, access, waiting).unwrap()).unwrap();
        assert_eq!(rows.total.to_answer, u64::from(visible));
        assert_eq!(rows.rows.len(), usize::from(visible));
    }
}

#[test]
fn profile_proof_is_required_and_continuations_cannot_change_membership_or_boot() {
    let f = Fixture::new();
    let here = WorkspaceId::new();
    let access = proof(here, workspace(&f));
    global(&f);
    let t = turns(&f, f.main, 1, false);
    for _ in 0..201 {
        question(&f, t, true, "Choice");
    }
    let first = Waiting {
        workspace: here,
        include_global: true,
        ..request(&f)
    };
    assert_eq!(
        query(&f, None, Query::Waiting(first)).err(),
        Some(Error::NotAllowed)
    );
    let rows: Rows =
        serde_json::from_value(query(&f, Some(&access), Query::Waiting(first)).unwrap()).unwrap();
    let next = Waiting {
        cursor: Some(rows.next.unwrap()),
        ..first
    };
    let more: Rows =
        serde_json::from_value(query(&f, Some(&access), Query::Waiting(next)).unwrap()).unwrap();
    assert_eq!(more.rows.len(), 1);
    let changed = proof(here, workspace(&f));
    let mut removed = access.clone();
    removed.homes.pop();
    for proof in [&changed, &removed] {
        assert_eq!(
            query(&f, Some(proof), Query::Waiting(next)).err(),
            Some(Error::InvalidRequest)
        );
    }
    assert_eq!(
        query(
            &f,
            None,
            Query::Waiting(Waiting {
                include_global: false,
                ..next
            })
        )
        .err(),
        Some(Error::InvalidRequest)
    );
    assert_eq!(
        read::query_at(
            &f.db,
            &f.who,
            Query::Waiting(next),
            Uuid::new_v4(),
            Some(&access)
        )
        .err(),
        Some(Error::InvalidRequest)
    );
    assert_eq!(
        query(
            &f,
            Some(&access),
            Query::Waiting(Waiting {
                workspace: workspace(&f),
                ..first
            })
        )
        .err(),
        Some(Error::NotAllowed)
    );
    assert_eq!(
        query(
            &f,
            Some(&removed),
            Query::Waiting(Waiting {
                filter: Some(Filter::Bot(f.bot)),
                ..first
            })
        )
        .err(),
        Some(Error::NotAllowed)
    );
}

#[test]
fn profile_result_and_history_follow_one_occurrence_and_leave_the_routine_at_home() {
    let mut f = Fixture::new();
    let here = WorkspaceId::new();
    let home = workspace(&f);
    let access = proof(here, home);
    let routine = f.create();
    let item = f
        .change(
            Change::RunNow {
                bot: f.bot,
                routine: routine.id,
                revision: 1,
            },
            1,
        )
        .occurrence
        .unwrap();
    let delivery = f.claim(&routine, 2);
    f.publish(&delivery, 3);
    global(&f);
    let waiting = Query::Waiting(Waiting {
        include_global: true,
        workspace: here,
        ..request(&f)
    });
    let before = query(&f, Some(&access), waiting.clone()).unwrap();
    assert_eq!(before["total"]["to_read"], 1);
    assert_eq!(before["rows"].as_array().unwrap().len(), 1);
    assert_eq!(
        list(&f, here, Some(&access))[0]
            .summary
            .as_ref()
            .unwrap()
            .pending_results,
        1
    );
    f.db.skip_routine_review(&f.who, Uuid::new_v4(), f.bot, item.id, 15)
        .unwrap();
    assert_eq!(
        query(&f, Some(&access), waiting).unwrap()["total"]["to_read"],
        0
    );
    assert_eq!(all(&f).total.to_read, 0);
    let days = HistoryDays {
        workspace: here,
        include_global: true,
        boundaries_ms: vec![0, 20],
    };
    assert_eq!(
        query(&f, Some(&access), Query::HistoryDays(days.clone())).unwrap()["any"],
        true
    );
    let handled = Handled {
        workspace: here,
        include_global: true,
        start_ms: 0,
        end_ms: 20,
        section: HistorySection::Cleared,
        cursor: None,
    };
    assert_eq!(
        query(&f, Some(&access), Query::Handled(handled)).unwrap()["rows"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let other = proof(here, WorkspaceId::new());
    assert_eq!(
        query(&f, Some(&other), Query::HistoryDays(days)).unwrap()["any"],
        false
    );
    assert_eq!(
        query(&f, Some(&other), Query::Handled(handled)).unwrap()["rows"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
    assert_eq!(workspace(&f), home);
}
