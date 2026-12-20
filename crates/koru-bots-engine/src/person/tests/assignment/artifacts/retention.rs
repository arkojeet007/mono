// SPDX-License-Identifier: MPL-2.0
//! Owner and worker commands against a real Room. Only delivery and the
//! gateway's byte carrier are synthetic. SQLite FK enforcement stays on.
use super::*;
use crate::person;

fn request(job: &mut Job, command: Command) -> Value {
    try_request(job, command).unwrap()
}
fn try_request(job: &mut Job, command: Command) -> Result<Value, Error> {
    person::handle(
        &mut job.f.db,
        &Default::default(),
        &mut Default::default(),
        person::Request {
            profile: None,
            owner: job.f.who.owner.clone(),
            sender: job.f.who.sender.clone(),
            command,
        },
        30,
    )
    .map(|reply| reply.0)
}
fn query(job: &mut Job, query: Query) -> Value {
    request(job, Command::Read { query })
}
fn create(job: &mut Job, name: &str) -> Uuid {
    let bot = Uuid::new_v4();
    let mut definition = job.f.bot.definition.clone();
    definition.name = name.into();
    definition.avatar = Some(3);
    request(
        job,
        Command::Change {
            id: Uuid::new_v4(),
            action: Change::Create { bot, definition },
        },
    );
    bot
}
fn add(job: &mut Job, bot: Uuid) {
    let cmd = Command::AddParticipant {
        id: Uuid::new_v4(),
        thread: job.thread,
        bot,
    };
    request(job, cmd.clone());
    assert_eq!(request(job, cmd)["replayed"], true);
}
fn bot_lifecycle(job: &mut Job, bot: Uuid, lifecycle: Lifecycle, source: Option<Uuid>) -> Uuid {
    let revision = query(job, Query::Bot { bot })["revision"].as_u64().unwrap();
    let id = Uuid::new_v4();
    request(
        job,
        Command::Change {
            id,
            action: Change::BotLifecycle {
                bot,
                revision,
                lifecycle,
                source,
            },
        },
    );
    id
}
fn delete(job: &mut Job, bot: Uuid) {
    bot_lifecycle(job, bot, Lifecycle::Trashed, None);
    let cmd = Command::PurgeBot {
        id: Uuid::new_v4(),
        bot,
    };
    let result = request(job, cmd.clone());
    assert!(
        !result["answer"]["threads"]
            .as_array()
            .unwrap()
            .contains(&json!(job.thread))
    );
    assert_eq!(request(job, cmd)["replayed"], true);
    assert!(
        !job.f
            .db
            .connection
            .prepare("PRAGMA foreign_key_check")
            .unwrap()
            .exists([])
            .unwrap()
    );
}
fn lifecycle(job: &mut Job, lifecycle: Lifecycle, source: Option<Uuid>) -> Uuid {
    let id = Uuid::new_v4();
    let revision = job.snapshot().thread.revision;
    let cmd = Command::Change {
        id,
        action: Change::ThreadLifecycle {
            thread: job.thread,
            revision,
            lifecycle,
            source,
        },
    };
    request(job, cmd.clone());
    assert_eq!(request(job, cmd)["replayed"], true);
    id
}

#[test]
fn held_room_owner_keeps_attribution_but_only_active_members_can_receive() {
    let mut job = Job::new();
    let thread = job.thread;
    let lead = job.f.bot.id;
    let other = create(&mut job, "Other");
    add(&mut job, other);
    let archive = bot_lifecycle(&mut job, lead, Lifecycle::Archived, None);
    let view = job.snapshot();
    assert_eq!(view.thread.bot, Some(other));
    assert!(
        view.participants
            .iter()
            .any(|p| p.bot == lead && !p.deleted)
    );
    let room = view.thread.room.unwrap();
    assert_eq!(room.lead_bot, Some(lead));
    assert!(
        room.participants
            .iter()
            .any(|p| p.bot_id == lead && !p.active)
    );
    let send = |to, mentions| Command::Send {
        workspace: None,
        from_card: None,
        envelope: messages::Envelope {
            id: Uuid::new_v4(),
            thread: Some(thread),
            to,
            mentions,
            body: "Review again".into(),
            attachments: vec![],
            references: vec![],
            in_reply_to: None,
            deadline_ms: None,
            reply_to: messages::ReplyTo::Thread,
        },
    };
    // The lead is still held. No fallback to a different speaker.
    assert!(matches!(
        try_request(&mut job, send(other, vec![])),
        Err(Error::NotAllowed)
    ));
    assert!(matches!(
        try_request(&mut job, send(other, vec![lead])),
        Err(Error::NotAllowed)
    ));
    let trash = bot_lifecycle(&mut job, lead, Lifecycle::Trashed, None);
    assert_eq!(job.snapshot().thread.bot, Some(other));
    request(&mut job, send(other, vec![other]));
    assert_eq!(
        job.f
            .db
            .connection
            .query_row(
                "SELECT bot FROM inbox WHERE thread=?1",
                [thread.to_string()],
                |r| r.get::<_, String>(0)
            )
            .unwrap(),
        other.to_string()
    );
    let summary = job.summary(ReferenceStatus::Working);
    assert!(
        summary
            .participants
            .iter()
            .any(|p| p.bot_id == lead && !p.active)
    );
    let other_hold = bot_lifecycle(&mut job, other, Lifecycle::Archived, None);
    let view = job.snapshot();
    assert!(view.thread.bot.is_none() && view.thread.settings.is_none());
    assert!(view.participants.iter().all(|p| !p.deleted));
    bot_lifecycle(&mut job, lead, Lifecycle::Active, Some(trash));
    assert_eq!(job.snapshot().thread.bot, None);
    bot_lifecycle(&mut job, lead, Lifecycle::Active, Some(archive));
    bot_lifecycle(&mut job, other, Lifecycle::Active, Some(other_hold));
    let view = job.snapshot();
    assert_eq!(view.thread.bot, Some(lead));
    // Restoring leaves the Bots paused. They can queue work again.
    assert!(
        view.thread
            .room
            .unwrap()
            .participants
            .iter()
            .all(|p| p.active)
    );
    assert_eq!(query(&mut job, Query::Bot { bot: lead })["paused"], true);
    request(&mut job, send(lead, vec![]));
}

#[test]
fn deleting_a_secondary_assignee_retires_the_exact_private_draft_and_its_uploads() {
    let mut job = Job::new();
    let lead = job.f.bot.id;
    let author = create(&mut job, "Notes");
    let prepare = Command::PrepareAssignment {
        id: Uuid::new_v4(),
        assignees: vec![lead, author],
        entity: job.request.entity.clone(),
    };
    let thread: Uuid = serde_json::from_value(request(&mut job, prepare)).unwrap();
    let file = crate::attachments::tests::record(thread, 1);
    job.f.db.stage_attachment(&job.f.who, &file).unwrap();
    delete(&mut job, author);
    assert!(assignment::retired_draft(&job.f.db.connection, &job.f.who, thread).unwrap());
    assert!(
        !job.f
            .db
            .connection
            .prepare("SELECT 1 FROM attachments WHERE thread=?1")
            .unwrap()
            .exists([thread.to_string()])
            .unwrap()
    );
    assert_eq!(
        request(&mut job, Command::CancelPreparedAssignment { thread }),
        json!([])
    );
    assert!(job.f.db.stage_attachment(&job.f.who, &file).is_err());
}

#[test]
fn removed_speakers_and_bound_file_stay_discoverable_until_explicit_room_purge() {
    let mut job = Job::new();
    let thread = job.thread;
    let workspace = job.request.entity.workspace_id;
    let lead = job.worker.bot;
    let author = create(&mut job, "Notes");
    let last = create(&mut job, "Budget");
    add(&mut job, author);
    add(&mut job, last);
    let (d, secret) = job.claim_session();
    job.f.db.delivery_accepted(d.turn, d.id).unwrap();
    let publish = output(&mut job, &secret, Uuid::new_v4());
    let id = publish.record.attachment.id.as_uuid();
    control(&mut job, Control::PublishArtifact(publish)).unwrap();
    job.publish(&d);
    request(
        &mut job,
        Command::Send {
            workspace: None,
            from_card: None,
            envelope: messages::Envelope {
                id: Uuid::new_v4(),
                to: lead,
                thread: Some(thread),
                mentions: vec![author],
                body: "Ask".into(),
                attachments: vec![],
                references: vec![],
                in_reply_to: None,
                deadline_ms: None,
                reply_to: messages::ReplyTo::Thread,
            },
        },
    );
    let d = job
        .f
        .db
        .claim_messages(
            author,
            thread,
            Uuid::new_v4(),
            Uuid::new_v4(),
            Resume::Rebuilt,
            256 * 1024,
            31,
        )
        .unwrap()
        .unwrap();
    job.f.db.delivery_accepted(d.turn, d.id).unwrap();
    let spoken = job.publish(&d);
    delete(&mut job, author);
    assert_eq!(job.snapshot().thread.room.unwrap().last_active_bot, None);
    delete(&mut job, lead);
    let snapshot = job.snapshot();
    assert_eq!(snapshot.thread.bot, Some(last));
    assert_eq!(snapshot.thread.room.unwrap().lead_bot, None);
    delete(&mut job, last);
    let view = query(&mut job, Query::Thread { thread });
    assert!(view["thread"]["bot"].is_null() && view["thread"]["settings"].is_null());
    let snapshot: ThreadView = serde_json::from_value(view).unwrap();
    assert!(
        snapshot
            .participants
            .iter()
            .any(|p| p.deleted && p.name == "Notes" && p.bot == author)
    );
    let members = snapshot.thread.room.unwrap().participants;
    assert_eq!(members.len(), 3);
    assert!(members.iter().all(|p| !p.active));
    assert_eq!(
        members.iter().find(|p| p.bot_id == author).unwrap().avatar,
        Some(3)
    );
    let history = query(&mut job, Query::History { thread, after: 0 });
    let message = history
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == json!(spoken))
        .unwrap();
    assert_eq!(message["sender_info"]["name"], "Notes");
    assert_eq!(message["sender_info"]["active"], false);
    let activity = query(
        &mut job,
        Query::Activity {
            workspace,
            after: None,
        },
    );
    assert_eq!(activity["items"][0]["thread"], json!(thread));
    assert!(activity["items"][0]["bot"].is_null());
    let rooms = |workspace| Query::WorkspaceRooms {
        workspace,
        after: None,
        limit: 1,
    };
    assert_eq!(
        query(&mut job, rooms(workspace))["items"][0]["id"],
        json!(thread)
    );
    assert_eq!(query(&mut job, rooms(Uuid::new_v4()))["items"], json!([]));
    let artifacts = query(
        &mut job,
        Query::ThreadArtifacts {
            thread,
            before: None,
            limit: 32,
        },
    );
    assert!(artifacts["items"][0]["bot"].is_null());
    assert_eq!(artifacts["items"][0]["bot_name_snapshot"], "Scout");
    assert!(
        matches!(control(&mut job,Control::Home{thread}),Ok(Reply::Home(w)) if w.as_uuid()==workspace)
    );
    assert!(
        matches!(control(&mut job,Control::ReadArtifact{thread,id}),Ok(Reply::Record(Some(record))) if record.attachment.id.as_uuid()==id)
    );
    let archive = lifecycle(&mut job, Lifecycle::Archived, None);
    let trash = lifecycle(&mut job, Lifecycle::Trashed, None);
    assert_eq!(
        query(
            &mut job,
            Query::TrashedConversations {
                workspace,
                after: None,
                limit: 10
            }
        )["items"][0]["id"],
        json!(thread)
    );
    assert_eq!(query(&mut job, rooms(workspace))["items"], json!([]));
    lifecycle(&mut job, Lifecycle::Active, Some(trash));
    assert!(job.snapshot().thread.lifecycle == Lifecycle::Archived);
    lifecycle(&mut job, Lifecycle::Active, Some(archive));
    let replacement = create(&mut job, "Replacement");
    add(&mut job, replacement);
    let resumed = job.snapshot();
    assert_eq!(resumed.thread.bot, Some(replacement));
    assert!(resumed.thread.settings.is_some());
    assert_eq!(resumed.thread.room.unwrap().lead_bot, Some(replacement));
    let prior = lifecycle(&mut job, Lifecycle::Trashed, None);
    assert!(matches!(
        try_request(
            &mut job,
            Command::PurgeThread {
                id: Uuid::new_v4(),
                bot: Some(replacement),
                thread,
                room: None
            }
        ),
        Err(Error::NotAllowed)
    ));
    lifecycle(&mut job, Lifecycle::Active, Some(prior));
    delete(&mut job, replacement);
    let first = lifecycle(&mut job, Lifecycle::Trashed, None);
    let before = job.snapshot().thread.revision;
    lifecycle(&mut job, Lifecycle::Active, Some(first));
    let source = lifecycle(&mut job, Lifecycle::Trashed, None);
    let revision = job.snapshot().thread.revision;
    let command = Uuid::new_v4();
    let confirm = |revision, source| Command::PurgeThread {
        id: command,
        bot: None,
        thread,
        room: Some(person::RoomConfirmation { revision, source }),
    };
    for stale in [
        confirm(before, first),
        confirm(revision, first),
        confirm(before, source),
    ] {
        assert!(matches!(try_request(&mut job, stale), Err(Error::Conflict)));
        assert!(matches!(
            control(&mut job, Control::ReadArtifact { thread, id }),
            Ok(Reply::Record(Some(_)))
        ));
    }
    let purge = Command::PurgeThread {
        id: command,
        bot: None,
        thread,
        room: Some(person::RoomConfirmation { revision, source }),
    };
    let wrong = person::Request {
        profile: None,
        owner: "another".into(),
        sender: job.f.who.sender.clone(),
        command: purge.clone(),
    };
    assert_eq!(
        person::handle(
            &mut job.f.db,
            &Default::default(),
            &mut Default::default(),
            wrong,
            31
        )
        .err(),
        Some(Error::NotAllowed)
    );
    assert_eq!(
        request(&mut job, purge.clone())["answer"]["threads"],
        json!([thread])
    );
    assert_eq!(request(&mut job, purge)["replayed"], true);
    assert!(try_request(&mut job, confirm(before, first)).is_err());
    assert!(control(&mut job, Control::ReadArtifact { thread, id }).is_err());
    assert_eq!(query(&mut job, rooms(workspace))["items"], json!([]));
    for table in [
        "room_floor",
        "thread_assignments",
        "thread_artifacts",
        "attachments",
        "messages",
        "participants",
    ] {
        assert!(
            !job.f
                .db
                .connection
                .prepare(&format!("SELECT 1 FROM {table} WHERE thread=?1"))
                .unwrap()
                .exists([thread.to_string()])
                .unwrap()
        );
    }
    assert!(
        job.f
            .db
            .connection
            .query_row("PRAGMA foreign_keys", [], |r| r.get::<_, bool>(0))
            .unwrap()
    );
    assert!(
        !job.f
            .db
            .connection
            .prepare("PRAGMA foreign_key_check")
            .unwrap()
            .exists([])
            .unwrap()
    );
}
