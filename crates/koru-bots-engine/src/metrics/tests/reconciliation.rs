// SPDX-License-Identifier: MPL-2.0
//! One month of underlying evidence. No precomputed dashboard rows or
//! retained rows are inserted. The last Bot goes through the real purge.
use super::*;
use crate::person::Query;
use serde_json::Value;

const UNIT: u64 = 100_000;
const END: i64 = 30 * window::DAY - 1;
const API_SAMPLES: u64 = 1_437;

// Name, turns, tokens (100k units), seconds, pages, last context (% and size).
type BotSample = (&'static str, u64, u64, u64, u64, u64, u64);
const BOTS: [BotSample; 8] = [
    ("CFO", 510, 594, 18_870, 17, 17, 1_000_000),
    ("Market", 390, 364, 12_090, 12, 54, 1_000_000),
    ("CTO", 348, 217, 10_092, 10, 61, 272_000),
    ("Engineer", 232, 118, 6_032, 8, 48, 272_000),
    ("Scout", 168, 81, 3_360, 7, 29, 256_000),
    ("Ops", 96, 28, 1_440, 4, 18, 200_000),
    ("Archived", 50, 20, 900, 1, 0, 0),
    ("Removed", 48, 64, 1_296, 2, 0, 0),
];

// Name, owner index, answered, failed, missed, skipped, cancelled,
// manual (subset), tokens (100k units), seconds, pages.
struct Routine {
    name: &'static str,
    owner: usize,
    outcomes: [u64; 5],
    manual: u64,
    tokens: u64,
    seconds: u64,
    pages: u64,
}

const ROUTINES: [Routine; 7] = [
    Routine {
        name: "Daily market brief",
        owner: 0,
        outcomes: [264, 0, 8, 4, 0],
        manual: 12,
        tokens: 276,
        seconds: 11880,
        pages: 14,
    },
    Routine {
        name: "Weekly investor pipeline",
        owner: 1,
        outcomes: [138, 0, 0, 0, 0],
        manual: 3,
        tokens: 233,
        seconds: 9936,
        pages: 11,
    },
    Routine {
        name: "Nightly repo health check",
        owner: 2,
        outcomes: [180, 4, 6, 0, 0],
        manual: 10,
        tokens: 142,
        seconds: 7360,
        pages: 6,
    },
    Routine {
        name: "Competitor pricing watch",
        owner: 3,
        outcomes: [94, 2, 0, 4, 0],
        manual: 9,
        tokens: 74,
        seconds: 2880,
        pages: 4,
    },
    Routine {
        name: "Inbox triage & digest",
        owner: 4,
        outcomes: [46, 0, 4, 4, 0],
        manual: 4,
        tokens: 24,
        seconds: 828,
        pages: 2,
    },
    Routine {
        name: "Soft deleted",
        owner: 6,
        outcomes: [8, 0, 0, 0, 2],
        manual: 2,
        tokens: 8,
        seconds: 144,
        pages: 1,
    },
    Routine {
        name: "Purged",
        owner: 7,
        outcomes: [14, 0, 0, 0, 2],
        manual: 2,
        tokens: 18,
        seconds: 378,
        pages: 1,
    },
];

// The same Bot can change account. Unknown work occurs both on a surviving
// Bot and on the one we purge, so losing either part breaks reconciliation.
type AccountSample = (Option<&'static str>, Option<&'static str>, u64, u64);
const ACCOUNTS: [AccountSample; 6] = [
    (Some("claude"), Some("personal"), 720, 662),
    (Some("claude"), Some("koru"), 364, 340),
    (Some("codex"), Some("work"), 402, 248),
    (Some("codex"), Some("personal"), 178, 87),
    (Some("grok"), None, 168, 81),
    (None, None, 10, 68),
];
const ROUTINE_ACCOUNT: [usize; 8] = [0, 1, 2, 3, 4, 1, 1, 1];
// For the non-Routine turns of each Bot, account index, turns, 100k units.
const CHATS: [&[(usize, u64, u64)]; 8] = [
    &[(0, 240, 264), (5, 6, 54)],
    &[(0, 216, 122), (1, 36, 9)],
    &[(2, 164, 75)],
    &[(2, 54, 31), (3, 82, 13)],
    &[(4, 122, 57)],
    &[(1, 96, 28)],
    &[(1, 42, 12)],
    &[(1, 30, 32), (5, 4, 14)],
];

fn id() -> String {
    Uuid::new_v4().to_string()
}

fn message(c: &Connection, thread: &str, sequence: u64, at: i64, kind: &str) -> String {
    let message = id();
    c.prepare_cached(
        "INSERT INTO messages(id,thread,sequence,sender,kind,payload,state,accepted_at_ms)
         VALUES(?1,?2,?3,'bot',?4,x'7b7d','published',?5)",
    )
    .unwrap()
    .execute(params![message, thread, sequence, kind, at])
    .unwrap();
    message
}

struct Operation<'a> {
    bot: &'a str,
    thread: &'a str,
    recorded: &'a str,
    executing: Option<&'a str>,
}
impl Operation<'_> {
    fn insert(&self, c: &Connection, state: &str, output: Option<(&str, &str)>) -> String {
        let binding = id();
        let op = id();
        c.execute("INSERT INTO tool_calls(binding,door_call,session,turn,generation,tool,argument_digest,details)
            VALUES(?1,?1,?1,?2,1,'page',zeroblob(32),x'7b7d')", params![binding,self.recorded]).unwrap();
        let lease = self
            .executing
            .map(|turn| serde_json::to_vec(&json!({"binding":{"turn":{"id":turn}}})).unwrap());
        c.execute("INSERT INTO operations(scope,bot,thread,id,argument_digest,recorded_call,intent,lease,state)
            VALUES('owner',?1,?2,?3,zeroblob(32),?4,x'7b7d',?5,?6)",
            params![self.bot,self.thread,op,binding,lease,state]).unwrap();
        if let Some((message, kind)) = output {
            c.execute(
                "INSERT INTO outputs(id,message,operation,scope,bot,thread,kind,reference)
                VALUES(?1,?2,?3,'owner',?4,?5,?6,x'7b7d')",
                params![id(), message, op, self.bot, self.thread, kind],
            )
            .unwrap();
        }
        op
    }
}

// Divide integer counters without losing the remainders.
fn share(total: u64, count: u64, index: u64) -> u64 {
    total / count + u64::from(index < total % count)
}
fn at(index: u64) -> i64 {
    END * (index as i64 + 1) / 1_843
}

#[derive(Default)]
struct Month {
    turns: u64,
    chats: u64,
    tokens: u64,
    reported: u64,
    tools: u64,
}
impl Month {
    fn details(
        &mut self,
        account: usize,
        tokens: u64,
        active_ms: u64,
        context: (u64, u64),
    ) -> Value {
        let (provider, account_id, ..) = ACCOUNTS[account];
        let mut details = json!({});
        if let Some(provider) = provider {
            details["provider"] = json!(provider);
            details["account"] = match account_id {
                Some(id) => json!({"kind":"managed","id":id}),
                None => json!({"kind":"system_default"}),
            };
        }
        let mut tools = Vec::new();
        for _ in 0..share(3412, 1842, self.turns) {
            tools.push(
                json!({"kind":TOOLS[self.tools as usize%7],"label":"sensitive",
                "ms":share(12_360_000,3412,self.tools),"succeeded":true}),
            );
            self.tools += 1;
        }
        let mut stats = json!({"active_ms":active_ms,"tools":tools});
        if context.1 > 0 {
            stats["context_usage"] = json!(context);
        }
        if tokens > 0 {
            // Partition each measured total into disjoint canonical counters.
            let part =
                |weight: u64| (self.tokens + tokens) * weight / 1486 - self.tokens * weight / 1486;
            let (read, write, answer, reasoning) = (part(1248), part(62), part(43), part(19));
            stats["usage"] = json!({"cached_input":"separate","cached_input_tokens":read,
                "cache_write_tokens":write, "input_tokens": tokens-read-write-answer-reasoning,
                "output_tokens":answer+reasoning,"reasoning_tokens":reasoning});
            if self.reported < API_SAMPLES {
                stats["usage"]["api_duration_ms"] =
                    json!(share(41_700_000, API_SAMPLES, self.reported));
            }
            self.reported += 1;
            self.tokens += tokens;
        }
        details["run_stats"] = stats;
        details
    }

    fn seed(&mut self, c: &Connection, workspace: WorkspaceId) -> Uuid {
        let ws = workspace.as_uuid().to_string();
        let room = id();
        c.execute("INSERT INTO threads(id,kind,title,lifecycle) VALUES(?1,'conversation','Room','active')",[&room]).unwrap();
        c.execute("INSERT INTO room_floor(thread,owner,workspace_id,updated_at_ms) VALUES(?1,'owner',?2,1)",params![room,ws]).unwrap();
        let removed = Uuid::new_v4();
        for (index, (name, turns, _, seconds, pages, percent, size)) in BOTS.into_iter().enumerate()
        {
            let bot = if index == 7 {
                removed.to_string()
            } else {
                id()
            };
            c.execute("INSERT INTO bots(id,owner,name,settings,access,knowledge_pages,visibility,lifecycle)
                VALUES(?1,'owner',?2,x'7b7d',CAST(json_object('workspace',?3) AS BLOB),x'5b5d','private',?4)",
                params![bot,name,ws,match index {6=>"archived",7=>"trashed",_=>"active"}]).unwrap();
            let main = id();
            let side = id();
            let assigned = id();
            let scheduled = id();
            let rid = id();
            let routine = ROUTINES.iter().find(|r| r.owner == index);
            for (thread, kind) in [
                (&main, "main"),
                (&side, "conversation"),
                (&assigned, "conversation"),
                (&scheduled, "routine"),
            ] {
                c.execute(
                    "INSERT INTO threads(id,bot,kind,title,lifecycle) VALUES(?1,?2,?3,'','active')",
                    params![thread, bot, kind],
                )
                .unwrap();
            }
            for thread in [&main, &side, &assigned, &scheduled, &room] {
                c.execute(
                    "INSERT INTO participants(thread,participant,kind) VALUES(?1,?2,'bot')",
                    params![thread, bot],
                )
                .unwrap();
            }
            c.execute("INSERT INTO thread_assignments(thread,owner,workspace_id,entity_kind,title_snapshot,excerpt_snapshot,supplied_context_json,created_at_ms,updated_at_ms)
                VALUES(?1,'owner',?2,'document','','',x'5b5d',1,1)",params![assigned,ws]).unwrap();
            let mut batches = vec![];
            let (mut count, mut remaining, mut outputs) = (turns, seconds, pages);
            if let Some(r) = routine {
                let recurrence =
                    RoutineRecurrenceRule::zoned("0 9 * * *".parse().unwrap(), "UTC").unwrap();
                c.execute("INSERT INTO routines(id,bot,thread,created_by,revision,grant_revision,source_policy_revision,name,objective,
                    recurrence,access,initial_access,effective_at_ms,created_at_ms,updated_at_ms,deleted_at_ms)
                    VALUES(?1,?2,?3,?1,1,1,1,?4,'',?5,x'7b7d',x'7b7d',1,1,1,?6)",
                    params![rid,bot,scheduled,r.name,serde_json::to_vec(&recurrence).unwrap(),(index==6).then_some(END)]).unwrap();
                let [ok, failed, missed, skipped, cancelled] = r.outcomes;
                let attempts = ok + failed;
                batches.push((ROUTINE_ACCOUNT[index], attempts, r.tokens));
                count -= attempts;
                remaining -= r.seconds;
                outputs -= r.pages;
                let mut stamp = END;
                for (state, n) in [
                    ("missed", missed),
                    ("skipped", skipped),
                    ("cancelled", cancelled),
                ] {
                    for _ in 0..n {
                        occurrence(c, &rid, stamp, false, state, None);
                        stamp -= 1;
                    }
                }
            }
            batches.extend_from_slice(CHATS[index]);
            let mut chat = 0;
            for (batch, (account, n, units)) in batches.into_iter().enumerate() {
                let scheduled_batch = routine.filter(|_| batch == 0);
                let unreported = if index == 0 && account == 0 && scheduled_batch.is_none() {
                    14
                } else {
                    0
                };
                for i in 0..n {
                    let stamp = at(self.turns);
                    let turn = id();
                    let (thread, state, ms, has_page) = if let Some(r) = scheduled_batch {
                        (
                            &scheduled,
                            if i < r.outcomes[0] {
                                "answered"
                            } else {
                                "interrupted"
                            },
                            share(r.seconds * 1000, n, i),
                            i < r.pages,
                        )
                    } else {
                        let thread = match self.chats {
                            0..288 => &main,
                            288..390 => &side,
                            390..938 => &assigned,
                            _ => &room,
                        };
                        let state = match self.chats {
                            20..61 => "stopped",
                            61..80 => "interrupted",
                            _ => "answered",
                        };
                        let ms = share(remaining * 1000, count, chat);
                        let has_page = chat < outputs;
                        chat += 1;
                        self.chats += 1;
                        (thread, state, ms, has_page)
                    };
                    let tokens = if i < n - unreported {
                        share(units * UNIT, n - unreported, i)
                    } else {
                        0
                    };
                    let context = if self.turns == 0 {
                        (720_000, 1_000_000)
                    } else {
                        (percent * size / 100, size)
                    };
                    let mut details = self.details(account, tokens, ms, context);
                    let reply = (state == "answered")
                        .then(|| message(c, thread, self.turns + 1, stamp, "words"));
                    if let Some(r) = scheduled_batch {
                        let manual = i < r.manual;
                        if state != "answered" {
                            details["routine"] = json!(rid);
                            details["routine_manual"] = json!(manual);
                        }
                        occurrence(
                            c,
                            &rid,
                            stamp,
                            manual,
                            if reply.is_some() {
                                "answered"
                            } else {
                                "failed"
                            },
                            reply.as_deref(),
                        );
                    }
                    c.prepare_cached("INSERT INTO turns(id,thread,bot,grant,state,generation,details,created_at_ms,reply_message)
                        VALUES(?1,?2,?3,x'7b7d',?4,?5,?6,?7,?8)").unwrap()
                        .execute(params![turn,thread,bot,state,self.turns+1,serde_json::to_vec(&details).unwrap(),stamp,reply]).unwrap();
                    if has_page {
                        Operation {
                            bot: &bot,
                            thread,
                            recorded: &turn,
                            executing: Some(&turn),
                        }
                        .insert(
                            c,
                            "applied",
                            Some((reply.as_deref().unwrap(), "page")),
                        );
                    }
                    self.turns += 1;
                }
            }
            assert_eq!(chat, count);
        }
        removed
    }
}

fn occurrence(
    c: &Connection,
    rid: &str,
    stamp: i64,
    manual: bool,
    state: &str,
    reply: Option<&str>,
) {
    c.prepare_cached("INSERT INTO routine_occurrences(id,routine,definition_revision,occurrence_ms,manual,state,reply,recorded_at_ms,updated_at_ms)
        VALUES(?1,?2,1,?3,?4,?5,?6,?3,?3)").unwrap().execute(params![id(),rid,stamp,manual,state,reply]).unwrap();
}

fn read(c: &Connection, who: &Person, req: &MetricsRequest) -> Snapshot {
    history(c, who, req, Uuid::nil(), 1, &SystemZone::utc()).unwrap()
}

fn page_data<T: serde::de::DeserializeOwned>(snapshot: &Snapshot, query: Query) -> T {
    let reply = page(snapshot, &query).unwrap();
    let MetricsOutcome::Ready(data) = serde_json::from_value(reply.0).unwrap() else {
        panic!("expected a ready page")
    };
    data
}

#[test]
fn one_month_reconciles_overview_bots_routines_and_accounts_before_and_after_purge() {
    let mut db = Database::in_memory().unwrap();
    let who = Person {
        owner: "owner".into(),
        sender: "person".into(),
    };
    let request = MetricsRequest {
        workspace: WorkspaceId::new(),
        scope: MetricsScope::Workspace,
        range: MetricsRange::Month,
        window: END,
        requester_id: Uuid::new_v4(),
        request_seq: 1,
    };
    let tx = db.connection.transaction().unwrap();
    let deleted = Month::default().seed(&tx, request.workspace);
    tx.commit().unwrap();
    let before = read(&db.connection, &who, &request);
    purge::bot(&mut db, &who, Uuid::new_v4(), deleted, END).unwrap();
    let snapshot = read(&db.connection, &who, &request);
    assert!(
        !db.connection
            .prepare("PRAGMA foreign_key_check")
            .unwrap()
            .exists([])
            .unwrap()
    );
    let overview: MetricsOverview = page_data(&snapshot, Query::MetricsOverview(request.clone()));
    assert_eq!(before.overview.totals, overview.totals);
    assert_eq!(before.overview.mix, overview.mix);
    assert_eq!(before.overview.tools, overview.tools);
    assert_eq!(before.overview.firings, overview.firings);
    assert_eq!(before.overview.activity, overview.activity);
    assert_eq!(before.overview.sources, overview.sources);
    assert_eq!(
        overview.totals,
        MetricsTotals {
            turns: 1842,
            answered: 1776,
            stopped: 41,
            failed: 25,
            tokens: 148_600_000,
            usage_reported_turns: 1828,
            measured_turns: 1842,
            active_ms: 54_080_000,
            pages: 61,
        }
    );
    assert_eq!(
        overview.mix,
        MetricsMix {
            cache_read: 124_800_000,
            uncached_input: 11_400_000,
            cache_write: 6_200_000,
            output_non_reasoning: 4_300_000,
            reasoning: 1_900_000,
            cache_split_reported_turns: 1828,
            reasoning_split_reported_turns: 1828,
            ..Default::default()
        }
    );
    assert_eq!(overview.sources, [288, 102, 548, 154, 708, 42]);
    assert_eq!(overview.active_days, 30);
    assert_eq!(overview.activity.len(), 30);
    assert_eq!(overview.activity.iter().map(|a| a.turns).sum::<u64>(), 1842);
    assert_eq!(
        overview.activity.iter().map(|a| a.tokens).sum::<u64>(),
        148_600_000
    );
    assert_eq!(
        (overview.api_ms, overview.api_measured_turns),
        (41_700_000, API_SAMPLES)
    );
    assert_eq!(overview.tools.iter().map(|t| t.calls).sum::<u64>(), 3412);
    assert_eq!(
        overview.tools.iter().map(|t| t.duration_ms).sum::<u64>(),
        12_360_000
    );
    assert_eq!(overview.operations_applied, 61);
    assert_eq!(overview.bot_count, 6);
    let p = MetricsPageRequest {
        request: request.clone(),
        sort: MetricsSort::Tokens,
        descending: true,
        cursor: None,
        expected_snapshot: Some(overview.snapshot.clone()),
    };
    let bots: MetricsBotsPage = page_data(&snapshot, Query::MetricsBotsPage(p.clone()));
    assert_eq!(bots.snapshot, overview.snapshot);
    assert!(bots.next.is_none());
    assert_eq!(bots.rows.len(), 8);
    for (i, (row, (name, turns, tokens, seconds, pages, percent, size))) in
        bots.rows.iter().zip(BOTS).enumerate()
    {
        if i < 6 {
            assert_eq!(row.name.as_deref(), Some(name));
            assert_eq!(row.last_context, Some((percent * size / 100, size)));
            assert!(row.bot_id.is_some());
        } else {
            assert_eq!(
                row.subtotal,
                Some(if i == 6 {
                    MetricsSubtotal::Inactive
                } else {
                    MetricsSubtotal::Deleted
                })
            );
            assert!(row.bot_id.is_none() && row.name.is_none());
        }
        let t = &row.totals;
        assert_eq!(
            (t.turns, t.tokens, t.active_ms, t.pages, t.measured_turns),
            (turns, tokens * UNIT, seconds * 1000, pages, turns),
            "{name}"
        );
    }

    let routines: MetricsRoutinesPage = page_data(&snapshot, Query::MetricsRoutinesPage(p));
    assert_eq!(routines.snapshot, overview.snapshot);
    assert!(routines.next.is_none());
    assert_eq!(routines.rows.len(), 7);
    let (mut measured, mut tokens, mut pages) = (0, 0, 0);
    for (i, (row, r)) in routines.rows.iter().zip(ROUTINES).enumerate() {
        if i < 5 {
            assert_eq!(row.name.as_deref(), Some(r.name));
            assert_eq!(row.bot_name.as_deref(), Some(BOTS[r.owner].0));
            assert!(row.recurrence.is_some());
        } else {
            assert_eq!(
                row.subtotal,
                Some(if i == 5 {
                    MetricsSubtotal::Inactive
                } else {
                    MetricsSubtotal::Deleted
                })
            );
            assert!(
                row.bot_id.is_none()
                    && row.thread_id.is_none()
                    && row.routine_id.is_none()
                    && row.name.is_none()
            );
        }
        let t = &row.totals;
        let f = &row.firings;
        assert_eq!(
            [f.answered, f.failed, f.missed, f.skipped, f.cancelled],
            r.outcomes
        );
        assert_eq!(f.manual, r.manual);
        assert_eq!(t.measured_turns, f.answered + f.failed);
        assert_eq!(
            (t.tokens, t.active_ms, t.pages),
            (r.tokens * UNIT, r.seconds * 1000, r.pages)
        );
        measured += t.measured_turns;
        tokens += t.tokens;
        pages += t.pages;
    }
    assert_eq!((measured, tokens, pages), (750, 77_500_000, 39));
    assert_eq!(overview.firings.total(), 784);
    assert_eq!(
        overview.firings,
        MetricsFiringCounts {
            answered: 744,
            failed: 6,
            missed: 18,
            skipped: 12,
            cancelled: 4,
            manual: 42,
        }
    );
    let weekly = read(
        &db.connection,
        &who,
        &MetricsRequest {
            scope: MetricsScope::Routine(routines.rows[1].routine_id.unwrap()),
            ..request
        },
    );
    assert_eq!(weekly.overview.totals, routines.rows[1].totals);
    assert_eq!(weekly.overview.sources, [0, 0, 0, 0, 135, 3]);
    assert_eq!(weekly.overview.firings, routines.rows[1].firings);

    for data in [&before.overview, &overview] {
        assert_eq!(data.by_provider_account.len(), 6);
        for (provider, account, turns, tokens) in ACCOUNTS {
            let row = data
                .by_provider_account
                .iter()
                .find(|r| r.provider.as_deref() == provider && r.account_id.as_deref() == account)
                .unwrap();
            assert_eq!(
                (row.totals.turns, row.totals.tokens),
                (turns, tokens * UNIT)
            );
        }
    }
}

#[test]
fn executing_lease_not_notice_or_intent_owns_page_across_range_cut_stop_and_purge() {
    let mut f = Fixture::v8();
    f.upgrade();
    let c = &f.db.connection;
    let bot = f.cto.to_string();
    let thread = f.room.to_string();
    let first: String = c
        .query_row(
            "SELECT id FROM turns WHERE bot=?1 AND thread=?2",
            params![bot, thread],
            |r| r.get(0),
        )
        .unwrap();
    c.execute("UPDATE turns SET state='interrupted' WHERE id=?1", [&first])
        .unwrap();
    let second = id();
    let stamp = window::DAY + 100;
    c.execute(
        "INSERT INTO turns(id,thread,bot,grant,state,generation,details,created_at_ms)
        VALUES(?1,?2,?3,x'7b7d','interrupted',2,x'7b7d',?4)",
        params![second, thread, bot, stamp],
    )
    .unwrap();
    let notice = message(c, &thread, 1, stamp, "setup_note");
    let mut action = Operation {
        bot: &bot,
        thread: &thread,
        recorded: &first,
        executing: Some(&second),
    };
    let op = action.insert(c, "applied", Some((&notice, "page")));
    // An additional non-page output and several questions must not multiply
    // any of the other child counts.
    c.execute(
        "INSERT INTO outputs(id,message,operation,scope,bot,thread,kind,reference)
            VALUES(?1,?2,?3,'owner',?4,?5,'task',x'7b7d')",
        params![id(), notice, op, bot, thread],
    )
    .unwrap();
    action.executing = None;
    action.insert(c, "refused", None);
    action.insert(c, "unresolved", None);
    for state in ["answered", "answered", "cancelled", "open"] {
        c.execute(
            "INSERT INTO questions(id,turn,prompt,state) VALUES(?1,?2,x'7b7d',?3)",
            params![id(), second, state],
        )
        .unwrap();
    }
    let req = MetricsRequest {
        workspace: f.ws,
        scope: MetricsScope::Thread(ChatId::from_uuid(f.room)),
        range: MetricsRange::Day,
        window: stamp,
        requester_id: Uuid::new_v4(),
        request_seq: 1,
    };
    let check = |f: &Fixture| {
        // Shift the rolling range by one millisecond. A falls out at
        // the exact instant B enters.
        let earlier = read(&f.db.connection, &f.who, &req).overview;
        let later = read(
            &f.db.connection,
            &f.who,
            &MetricsRequest {
                window: stamp + 1,
                ..req.clone()
            },
        )
        .overview;
        assert_eq!(
            (
                earlier.totals.pages,
                earlier.operations_applied,
                earlier.operations_refused,
                earlier.operations_unresolved
            ),
            (0, 0, 1, 1)
        );
        assert_eq!(
            (
                later.totals.pages,
                later.operations_applied,
                later.operations_refused,
                later.operations_unresolved
            ),
            (1, 1, 0, 0)
        );
        assert_eq!(
            (later.questions_answered, later.questions_cancelled),
            (2, 1)
        );
        assert_eq!(later.totals.turns, 1);
    };
    check(&f);
    let published = message(c, &thread, 2, stamp, "words");
    c.execute(
        "UPDATE outputs SET message=?1 WHERE operation=?2",
        params![published, op],
    )
    .unwrap();
    check(&f);
    c.execute(
        "UPDATE turns SET state='stopped',stopped=1 WHERE id=?1",
        [&second],
    )
    .unwrap();
    check(&f);
    f.purge_bot();
    check(&f);
    assert!(
        !f.db
            .connection
            .prepare("PRAGMA foreign_key_check")
            .unwrap()
            .exists([])
            .unwrap()
    );
}
