// SPDX-License-Identifier: MPL-2.0
use super::stack::{Stack, until};
use koru_ai_core::ChatId;
use koru_ai_wire::bot_threads::Command;
use koru_bots_engine::{messages, person};
use serde_json::{Value, json};
use std::time::Duration;
use uuid::Uuid;
#[path = "scenarios/collaboration.rs"]
mod collaboration;

/// Explicit disposable-root synthetic provider only. The source is synthetic
/// and the harness has no editor, so the origin link must remain pending.
pub fn assignment(stack: &Stack, bot: Uuid, main: Uuid) {
    use koru_ai_wire::bot_threads::{EntityOrigin, ReferenceTarget};
    let id = Uuid::new_v4();
    let assignees = vec![koru_ai_core::bots::BotId::from_uuid(bot)];
    let entity = EntityOrigin {
        entity_kind: "paragraph".into(),
        workspace_id: stack.workspace.as_uuid(),
        document_id: stack.role,
        node_id: Some(Uuid::new_v4()),
        title_snapshot: "Synthetic source".into(),
        excerpt_snapshot: "Review the supplied file".into(),
    };
    let reserved = stack.thread(Command::PrepareAssignment {
        id,
        assignees: assignees.clone(),
        entity: entity.clone(),
    });
    let thread: ChatId = serde_json::from_value(reserved["thread"].clone()).unwrap();
    let file = Uuid::new_v4();
    let upload = stack
        .http()
        .put(format!(
            "{}/v1/ai/chats/{}/attachments/{file}",
            stack.endpoint,
            thread.as_uuid()
        ))
        .bearer_auth(&stack.bearer)
        .query(&[("name", "assignment.txt"), ("source", "drop")])
        .body("SYNTHETIC FILE")
        .send()
        .unwrap();
    assert!(upload.status().is_success(), "prepared assignment upload");
    let assign = Command::Assign {
        mentions: vec![],
        id,
        thread: Some(thread),
        assignees,
        entity,
        instructions: "SYNTHETIC ASSIGNMENT".into(),
        supplied_context: vec![],
        attachments: vec![file],
    };
    let accepted = stack.thread(assign.clone());
    let replay = stack.thread(assign);
    assert_eq!(replay["replayed"], true);
    assert_eq!(replay["message"], accepted["message"]);
    assert_eq!(replay["thread"], json!(thread));
    until(
        "assignment reaches provider and saves a page",
        Duration::from_secs(90),
        || {
            let page = stack.thread(Command::ReferenceSummaries {
                include_global: false,
                workspace: None,
                targets: vec![ReferenceTarget::Conversation { thread }],
            });
            let row = &page["items"][0];
            if row["status"] != "replied" {
                return false;
            }
            assert_eq!(row["artifact_count"], 2);
            assert_eq!(row["primary_artifact"]["title"], "Synthetic engine result");
            assert_eq!(row["link_state"], "pending");
            assert_eq!(row["origin"]["document_id"], json!(stack.role));
            true
        },
    );
    let page = stack.thread(Command::ThreadArtifacts {
        thread,
        before: None,
        limit: 32,
    });
    let artifacts = page["items"].as_array().unwrap();
    assert_eq!(artifacts.len(), 2);
    assert_eq!(artifacts[0]["kind"], "document");
    assert_eq!(artifacts[1]["kind"], "file");
    assert_eq!(artifacts[1]["title"], "answer.csv");
    let attachment = artifacts[1]["attachment_id"].as_str().unwrap();
    let download = |id: &str| {
        stack
            .http()
            .get(format!(
                "{}/v1/ai/chats/{thread}/attachments/{id}?artifact=true",
                stack.endpoint
            ))
            .bearer_auth(&stack.bearer)
            .send()
            .unwrap()
    };
    assert_eq!(download(&file.to_string()).status().as_u16(), 403);
    assert_eq!(
        download(attachment)
            .error_for_status()
            .unwrap()
            .bytes()
            .unwrap()
            .as_ref(),
        b"answer\n42\n"
    );
    let rows = history(stack, thread.as_uuid());
    let rows = rows.as_array().unwrap();
    assert_eq!(
        rows.iter()
            .filter(|r| r["kind"] == "setup_note"
                && r["content"]["references"][0]["artifact"] == artifacts[1]["id"])
            .count(),
        1
    );
    assert_eq!(
        rows.iter()
            .filter(|r| r["id"] == accepted["message"])
            .count(),
        1
    );
    assert_eq!(
        rows.iter()
            .filter(|r| r["content"]["body"] == "SYNTHETIC COMPLETE")
            .count(),
        1
    );
    assert_eq!(
        history(stack, main)
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["content"]["references"][0]["thread"] == json!(thread))
            .count(),
        1
    );
    println!(
        "PASS synthetic assignment upload, tool retry, page and CSV publication, authorized download and Main reference"
    );
}

fn conversation(stack: &Stack, bot: Uuid) -> Uuid {
    let answer = stack.person(person::Command::Change {
        id: Uuid::new_v4(),
        action: person::Change::Conversation {
            bot,
            title: "Synthetic side conversation".into(),
        },
    });
    serde_json::from_value(answer["answer"]["id"].clone()).unwrap()
}
pub fn branch_output(stack: &Stack, bot: Uuid, thread: Uuid, attachment: Uuid) {
    let original = history(stack, thread);
    let through: Uuid = serde_json::from_value(
        original
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["content"]["body"] == "SYNTHETIC COMPLETE")
            .unwrap()["id"]
            .clone(),
    )
    .unwrap();
    let branch = ChatId::new();
    let id = Uuid::new_v4();
    let request = Command::Branch {
        id,
        thread: ChatId::from_uuid(thread),
        branch,
        through,
        title: "Synthetic branch".into(),
    };
    stack.thread(request.clone());
    assert_eq!(stack.thread(request)["replayed"], true);
    let cards = stack.thread(Command::Cards {
        thread: branch,
        after: None,
    });
    assert_eq!(
        cards["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["kind"] == "output" && !c["document"].is_null())
            .count(),
        1
    );
    let url = format!(
        "{}/v1/ai/chats/{}/attachments/{attachment}",
        stack.endpoint,
        branch.as_uuid()
    );
    let bytes = stack
        .http()
        .get(url)
        .bearer_auth(&stack.bearer)
        .send()
        .unwrap()
        .error_for_status()
        .unwrap()
        .bytes()
        .unwrap();
    assert_eq!(&bytes[..], b"SYNTHETIC FILE");
    send(stack, bot, branch.as_uuid(), "SYNTHETIC BRANCH CONTINUE");
    until(
        "branch uses copied attachment context",
        Duration::from_secs(45),
        || {
            history(stack, branch.as_uuid())
                .as_array()
                .unwrap()
                .iter()
                .filter(|m| m["content"]["body"] == "SYNTHETIC COMPLETE")
                .count()
                == 2
        },
    );
    println!(
        "PASS public Branch retry, output projection, copied attachment HTTP read and provider input"
    );
}
fn send(stack: &Stack, bot: Uuid, thread: Uuid, body: &str) {
    stack.send(messages::Envelope {
        mentions: vec![],
        id: Uuid::new_v4(),
        to: bot,
        thread: Some(thread),
        in_reply_to: None,
        body: body.into(),
        attachments: vec![],
        references: vec![json!({"kind":"fixture_workspace","workspace":stack.workspace})],
        deadline_ms: None,
        reply_to: Default::default(),
    });
}
fn history(stack: &Stack, thread: Uuid) -> Value {
    stack.thread(Command::History {
        thread: ChatId::from_uuid(thread),
        before: None,
    })["messages"]
        .clone()
}
fn completed(stack: &Stack, thread: Uuid) {
    until(
        "synthetic conversation publishes",
        Duration::from_secs(45),
        || {
            let messages = history(stack, thread);
            let messages = messages.as_array().unwrap();
            assert!(
                !messages
                    .iter()
                    .any(|m| m["content"]["references"][0]["notice"] == "session_setup_failed"),
                "provider setup failure"
            );
            messages
                .iter()
                .any(|m| m["content"]["body"] == "SYNTHETIC COMPLETE")
        },
    );
}
pub fn run(stack: &mut Stack, bot: Uuid) {
    let holding = conversation(stack, bot);
    send(stack, bot, holding, "HOLD");
    let mut turn = Value::Null;
    until("held turn running", Duration::from_secs(20), || {
        let snapshot = stack.thread(Command::Read {
            thread: ChatId::from_uuid(holding),
        });
        turn = snapshot["snapshot"]["turns"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["state"] == "running")
            .cloned()
            .unwrap_or(Value::Null);
        !turn.is_null()
    });
    let other = conversation(stack, bot);
    send(stack, bot, other, "PARALLEL");
    completed(stack, other);
    assert_eq!(
        stack
            .status()
            .workers
            .iter()
            .filter(|w| w.bot == bot.to_string())
            .count(),
        1,
        "one worker serves both conversations"
    );
    let active: koru_ai_wire::bot_threads::ActiveTurn = serde_json::from_value(turn).unwrap();
    let stop_turn = koru_ai_wire::bot_threads::Turn {
        id: active.id,
        generation: active.generation,
        worker: active.worker.unwrap(),
        session: active.session.unwrap(),
    };
    stack.thread(Command::Stop {
        id: Uuid::new_v4(),
        turn: stop_turn,
    });
    until(
        "stopped thread has durable notice",
        Duration::from_secs(20),
        || {
            history(stack, holding).as_array().unwrap().iter().any(|m| {
                m["content"]["references"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|r| r["notice"] == "turn_stopped")
            })
        },
    );
    println!("PASS two conversations share one worker; Stop preserves the other conversation");

    let recovering = conversation(stack, bot);
    send(stack, bot, recovering, "RECOVER");
    until(
        "native write applied before crash",
        Duration::from_secs(30),
        || stack.root.join("recovery.ready").exists(),
    );
    // The flag is released only after the old process is gone, so it cannot
    // publish in the gap before its engine is killed.
    stack.restart_after_write();
    completed(stack, recovering);
    let outputs = stack.person(person::Command::Read {
        query: person::Query::Outputs {
            thread: recovering,
            after: None,
        },
    });
    assert_eq!(
        outputs["items"].as_array().unwrap().len(),
        1,
        "rebuild did not repeat the applied native effect"
    );
    assert!(
        !history(stack, holding)
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["content"]["body"] == "SYNTHETIC COMPLETE"),
        "Stop survives restart"
    );
    println!(
        "PASS abrupt engine death after applied write; rebuilt input replays one native effect and publishes"
    );
    collaboration::run(stack, bot);
}
