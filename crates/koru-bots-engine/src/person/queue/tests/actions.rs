// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::{
    messages::Receipt,
    person::{self, Command, Query},
    routines::Routine,
};

pub(super) fn publish(f: &mut Fixture, routine: &Routine, start: i64, time: i64) -> Uuid {
    let run = f
        .change(
            Change::RunNow {
                bot: f.bot,
                routine: routine.id,
                revision: routine.revision,
            },
            start,
        )
        .occurrence
        .unwrap()
        .id;
    let d = f.claim(routine, start + 1);
    f.publish(&d, time);
    run
}

fn clear_cmd(
    bot: Uuid,
    routine: Option<Uuid>,
    through_sequence: Option<u64>,
    through_ms: Option<i64>,
) -> Command {
    Command::ClearRoutineReviews {
        id: Uuid::new_v4(),
        bot,
        routine,
        through_sequence,
        through_ms,
    }
}

fn call(f: &mut Fixture, command: Command, time: i64) -> Result<Receipt<u64>, Error> {
    let request = person::Request {
        profile: None,
        command,
        owner: f.who.owner.clone(),
        sender: f.who.sender.clone(),
    };
    let request = serde_json::from_slice(&serde_json::to_vec(&request).unwrap()).unwrap();
    let answer = person::handle(
        &mut f.db,
        &Default::default(),
        &mut Default::default(),
        request,
        time,
    )?;
    Ok(serde_json::from_value(answer.0).unwrap())
}

fn add_nonresults(f: &Fixture) {
    let main = turns(f, f.main, 3, false);
    question(f, main, true, "Answer");
    let approval = question(f, main, true, "Approve");
    f.db.connection
        .execute(
            "UPDATE questions SET prompt=?1 WHERE id=?2",
            params![
                serde_json::to_vec(&json!({"kind":"approval","summary":"Approve","choices":[]}))
                    .unwrap(),
                approval.to_string()
            ],
        )
        .unwrap();
    turns(f, side(f), 4, true);
    let room = side(f).to_string();
    let target = Uuid::new_v4().to_string();
    let bot = f.bot.to_string();
    let c = &f.db.connection;
    c.execute(
        "INSERT INTO room_floor(thread,owner,workspace_id,paused_reason,updated_at_ms)
        VALUES(?1,?2,?3,'hop_limit',5)",
        params![room, f.who.owner, workspace(f).as_uuid().to_string()],
    )
    .unwrap();
    c.execute(
        "INSERT INTO messages(id,thread,sequence,sender,kind,payload,state,accepted_at_ms)
        VALUES(?1,?2,1,?3,'words',x'7b7d','accepted',5)",
        params![target, room, bot],
    )
    .unwrap();
    c.execute(
        "INSERT INTO obligations(id,thread,message,bot,state,accepted_at_ms)
        VALUES(?1,?2,?1,?3,'owed',5)",
        params![target, room, bot],
    )
    .unwrap();
    c.execute(
        "INSERT INTO inbox(id,thread,message,bot,accepted_at_ms,priority)
        VALUES(?1,?2,?1,?3,5,1)",
        params![target, room, bot],
    )
    .unwrap();
}

#[test]
fn captured_menu_clears_only_counted_results_despite_ties_clock_reversal_and_retries() {
    let mut f = Fixture::new();
    let a = f.create();
    let b = f.create();
    let first = publish(&mut f, &a, 10, 12);
    let second = publish(&mut f, &b, 20, 22);
    let third = publish(&mut f, &a, 30, 32);
    add_nonresults(&f);
    let snapshot = all(&f);
    assert_eq!(
        snapshot.total,
        Count {
            to_answer: 4,
            to_read: 3
        }
    );
    let through_a = snapshot
        .routines
        .iter()
        .find(|r| r.share.routine == a.id)
        .unwrap()
        .through_sequence;
    let through_bot = snapshot
        .groups
        .iter()
        .find(|g| g.bot == Some(f.bot))
        .unwrap()
        .through_sequence;
    let clear_a = clear_cmd(f.bot, Some(a.id), through_a, None);
    let clear_bot = clear_cmd(f.bot, None, through_bot, None);
    let tied = publish(&mut f, &a, 40, 32);
    let backdated = publish(&mut f, &b, 50, 1);
    let before = f.db.assign_summary_rev();
    let receipt = call(&mut f, clear_a.clone(), 60).unwrap();
    assert_eq!((receipt.answer, receipt.replayed), (2, false));
    assert!(f.db.assign_summary_rev() > before);
    let revision = f.db.assign_summary_rev();
    let retry = call(&mut f, clear_a.clone(), 61).unwrap();
    assert_eq!((retry.answer, retry.replayed), (2, true));
    assert_eq!(f.db.assign_summary_rev(), revision);
    // A second window already settled the very result at the Bot boundary.
    assert_eq!(call(&mut f, clear_bot.clone(), 62).unwrap().answer, 1);
    assert!(call(&mut f, clear_bot, 63).unwrap().replayed);
    let mut changed = clear_a;
    if let Command::ClearRoutineReviews {
        through_sequence, ..
    } = &mut changed
    {
        *through_sequence = all(&f)
            .routines
            .iter()
            .find(|r| r.share.routine == a.id)
            .unwrap()
            .through_sequence;
    }
    assert_eq!(call(&mut f, changed, 64).err(), Some(Error::Conflict));
    assert_eq!(
        all(&f).total,
        Count {
            to_answer: 4,
            to_read: 2
        }
    );
    for (run, at) in [
        (first, Some(60)),
        (second, Some(62)),
        (third, Some(60)),
        (tied, None),
        (backdated, None),
    ] {
        let row =
            f.db.connection
                .query_row(
                    "SELECT review,reviewed_at_ms FROM routine_occurrences WHERE id=?1",
                    [run.to_string()],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<i64>>(1)?)),
                )
                .unwrap();
        assert_eq!(row.0, if at.is_some() { "skipped" } else { "pending" });
        assert_eq!(row.1, at);
    }
}

#[test]
fn profile_listing_proof_cannot_authorize_or_replay_a_sequence_clear() {
    let mut f = Fixture::new();
    let routine = f.create();
    publish(&mut f, &routine, 1, 3);
    let through = all(&f).routines[0].through_sequence;
    let command = clear_cmd(f.bot, Some(routine.id), through, None);
    let elsewhere = WorkspaceId::new().as_uuid();
    let forged = person::Request {
        owner: f.who.owner.clone(),
        sender: f.who.sender.clone(),
        command: command.clone(),
        profile: Some(person::ProfileWorkspaces {
            workspace: elsewhere,
            profile: Uuid::new_v4(),
            homes: vec![elsewhere, workspace(&f).as_uuid()],
        }),
    };
    for expected in [1, 0] {
        assert_eq!(
            person::handle(
                &mut f.db,
                &Default::default(),
                &mut Default::default(),
                forged.clone(),
                5,
            )
            .err(),
            Some(Error::NotAllowed)
        );
        assert_eq!(all(&f).total.to_read, expected);
        let receipt = call(&mut f, command.clone(), 6).unwrap();
        assert_eq!(receipt.answer, 1);
        assert_eq!(receipt.replayed, expected == 0);
    }
}

#[test]
fn clear_checks_current_visibility_scope_and_receipt_atomicity() {
    let mut f = Fixture::new();
    let a = f.create();
    let b = f.create();
    let run = publish(&mut f, &a, 10, 12);
    let through = all(&f).routines[0].through_sequence.unwrap();
    let bot = f.bot;
    let command = clear_cmd(bot, Some(a.id), Some(through), None);
    for invalid in [
        clear_cmd(bot, None, None, None),
        clear_cmd(bot, None, Some(through), Some(13)),
        clear_cmd(bot, None, Some(0), None),
        clear_cmd(bot, None, Some(u64::MAX), None),
    ] {
        assert_eq!(call(&mut f, invalid, 20).err(), Some(Error::InvalidRequest));
    }
    for wrong in [
        clear_cmd(bot, Some(b.id), Some(through), None),
        clear_cmd(bot, None, Some(through + 1), None),
    ] {
        assert_eq!(call(&mut f, wrong, 20).err(), Some(Error::NotAllowed));
    }
    let owner = std::mem::replace(&mut f.who.owner, "other".into());
    assert_eq!(
        call(&mut f, command.clone(), 20).err(),
        Some(Error::NotAllowed)
    );
    f.who.owner = owner;
    f.db.connection.execute_batch("CREATE TEMP TRIGGER full BEFORE INSERT ON receipts BEGIN SELECT RAISE(ABORT,'fixture'); END;").unwrap();
    assert!(call(&mut f, command.clone(), 21).is_err());
    f.db.connection.execute_batch("DROP TRIGGER full").unwrap();
    assert_eq!(all(&f).total.to_read, 1);
    f.change(
        Change::Delete {
            bot,
            routine: a.id,
            revision: a.revision,
        },
        22,
    );
    let review = |f: &Fixture, from_card| {
        person::read::query(
            &f.db,
            &f.who,
            Query::RoutineReview {
                bot,
                occurrence: run,
                offset: 0,
                from_card,
            },
        )
    };
    assert!(review(&f, true).is_ok());
    assert_eq!(call(&mut f, command.clone(), 23).unwrap().answer, 1);
    assert_eq!(review(&f, true).err(), Some(Error::AlreadySettled));
    assert!(review(&f, false).is_ok());
    f.db.connection
        .execute(
            "DELETE FROM participants WHERE thread=?1 AND kind='person'",
            [a.thread.to_string()],
        )
        .unwrap();
    assert_eq!(call(&mut f, command, 24).err(), Some(Error::NotAllowed));
    assert_eq!(review(&f, true).err(), Some(Error::NotAllowed));
}

#[test]
fn sequence_clear_cannot_be_downgraded_even_by_a_lenient_worker() {
    #[derive(serde::Deserialize)]
    struct Old {
        through_ms: i64,
    }
    let mut f = Fixture::new();
    let a = f.create();
    publish(&mut f, &a, 10, 12);
    let through = all(&f).routines[0].through_sequence;
    let current = clear_cmd(f.bot, None, through, None);
    assert!(serde_json::from_value::<Old>(serde_json::to_value(current).unwrap()).is_err());
    let old = clear_cmd(f.bot, None, None, Some(12));
    let bytes = serde_json::to_value(&old).unwrap();
    assert!(bytes.get("through_sequence").is_none());
    assert_eq!(serde_json::from_value::<Old>(bytes).unwrap().through_ms, 12);
    assert_eq!(call(&mut f, old.clone(), 13).unwrap().answer, 1);
    assert!(call(&mut f, old, 14).unwrap().replayed);
}
