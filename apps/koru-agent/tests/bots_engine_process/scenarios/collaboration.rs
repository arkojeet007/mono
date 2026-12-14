// SPDX-License-Identifier: MPL-2.0
use super::*;

pub fn run(stack: &Stack, asker: Uuid) {
    let mut targets = vec![];
    for _ in 0..2 {
        let bot = Uuid::new_v4();
        stack.person(person::Command::Change {
            id: Uuid::new_v4(),
            action: person::Change::Create {
                bot,
                definition: person::Definition {
                    name: "Synthetic collaborator".into(),
                    avatar: None,
                    configuration: koru_bots_engine::configuration::Configuration {
                        fresh_session: false,
                        folder_since_ms: None,
                        switched_at_ms: None,
                        provider: "codex".parse().unwrap(),
                        selection: Default::default(),
                        working_folder: None,
                    },
                    access: koru_delegate_core::CapturedBotPolicy {
                        workspace: stack.workspace,
                        destination: stack.workspace,
                        access: koru_delegate_core::BotAccess::Workspace,
                        selected_pages: Default::default(),
                        connections: Default::default(),
                    },
                    role: Some(stack.role),
                    knowledge: vec![],
                    memory: None,
                },
            },
        });
        targets.push(bot);
    }
    let origins = [conversation(stack, asker), conversation(stack, asker)];
    for thread in origins {
        stack.send(messages::Envelope {
            mentions: vec![],
            id: Uuid::new_v4(),
            to: asker,
            thread: Some(thread),
            in_reply_to: None,
            body: "COLLABORATE".into(),
            attachments: vec![],
            references: vec![json!({"targets":targets})],
            deadline_ms: None,
            reply_to: Default::default(),
        });
    }
    for thread in origins {
        until(
            "Bot answers return to their origin",
            Duration::from_secs(45),
            || {
                history(stack, thread)
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|m| m["content"]["body"] == "SYNTHETIC COLLABORATION COMPLETE")
            },
        );
        let messages = history(stack, thread);
        let sides: Vec<Uuid> = messages
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["kind"] == "thread_reference")
            .map(|m| {
                serde_json::from_value(m["content"]["references"][0]["thread"].clone()).unwrap()
            })
            .collect();
        assert_eq!(sides.len(), 2, "one side per recipient despite tool retry");
        for side in sides {
            until(
                "side answer is readable without joining",
                Duration::from_secs(30),
                || {
                    history(stack, side)
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|m| m["content"]["body"] == "SYNTHETIC CHILD COMPLETE")
                },
            );
            let snapshot = stack.thread(Command::Read {
                thread: ChatId::from_uuid(side),
            });
            assert_eq!(snapshot["snapshot"]["joined"], false);
            let join = Command::Join {
                id: Uuid::new_v4(),
                thread: ChatId::from_uuid(side),
            };
            stack.thread(join.clone());
            assert_eq!(stack.thread(join)["replayed"], true);
            assert_eq!(
                stack.thread(Command::Read {
                    thread: ChatId::from_uuid(side)
                })["snapshot"]["joined"],
                true
            );
        }
        let cards = stack.thread(Command::Cards {
            thread: ChatId::from_uuid(thread),
            after: None,
        });
        assert_eq!(
            cards["items"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|c| c["kind"] == "thread")
                .count(),
            2
        );
    }
    println!(
        "PASS two origins each ask two Bots through authenticated tools; side answers return to each origin"
    );
    room(stack, asker, targets[0]);
}

// The existing fixture has one extra Bot in this same workspace. Only the
// selected peer should be visible to the lead as a Room member.
fn room(stack: &Stack, lead: Uuid, peer: Uuid) {
    use koru_ai_core::bots::BotId;
    use koru_ai_wire::bot_threads::EntityOrigin;
    let accepted = stack.thread(Command::Assign {
        id: Uuid::new_v4(),
        thread: None,
        assignees: vec![BotId::from_uuid(lead), BotId::from_uuid(peer)],
        mentions: vec![],
        entity: EntityOrigin {
            entity_kind: "paragraph".into(),
            workspace_id: stack.workspace.as_uuid(),
            document_id: stack.role,
            node_id: Some(Uuid::new_v4()),
            title_snapshot: "Synthetic Room source".into(),
            excerpt_snapshot: "Review together".into(),
        },
        instructions: "SYNTHETIC ROOM".into(),
        supplied_context: vec![],
        attachments: vec![],
    });
    let thread: ChatId = serde_json::from_value(accepted["thread"].clone()).unwrap();
    until(
        "second Room speaker publishes",
        Duration::from_secs(90),
        || {
            let page = history(stack, thread.as_uuid());
            let rows = page.as_array().unwrap();
            assert!(
                !rows
                    .iter()
                    .any(|m| m["content"]["references"][0]["notice"] == "session_setup_failed"),
                "Room worker setup failure"
            );
            rows.iter()
                .any(|m| m["content"]["body"] == "SYNTHETIC ROOM PEER COMPLETE")
        },
    );
    let page = history(stack, thread.as_uuid());
    let words: Vec<_> = page
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["kind"] == "words")
        .collect();
    assert_eq!(words.len(), 4);
    assert_eq!(words[0]["id"], accepted["message"]);
    assert_eq!(words[1]["content"]["body"], "SYNTHETIC ROOM HANDOFF");
    assert_eq!(words[1]["content"]["references"][0]["to"], json!(peer));
    assert_eq!(words[2]["content"]["body"], "SYNTHETIC ROOM LEAD COMPLETE");
    assert_eq!(words[3]["content"]["body"], "SYNTHETIC ROOM PEER COMPLETE");
    assert_eq!(words[3]["content"]["in_reply_to"], words[1]["id"]);
    for (m, bot) in words[1..].iter().zip([lead, lead, peer]) {
        assert_eq!(m["sender"], json!(bot));
        assert_eq!(m["sender_info"]["bot_id"], json!(bot));
        assert_eq!(m["sender_info"]["active"], true);
    }
    let snapshot = stack.thread(Command::Read { thread });
    let room = &snapshot["snapshot"]["room"];
    assert_eq!(room["lead_bot"], json!(lead));
    assert_eq!(room["last_active_bot"], json!(peer));
    assert_eq!(room["hop_count"], 1);
    assert_eq!(room["participants"].as_array().unwrap().len(), 2);
    assert_eq!(snapshot["snapshot"]["waiting_messages"], 0);
    let trace = std::fs::read_to_string(stack.root.join("provider.trace")).unwrap();
    assert_eq!(
        trace
            .lines()
            .filter(|s| *s == "room-handoff-delivered")
            .count(),
        1
    );
    println!(
        "PASS two-Bot Room assignment, replayed handoff, one peer delivery and ordered speaker history"
    );
}
