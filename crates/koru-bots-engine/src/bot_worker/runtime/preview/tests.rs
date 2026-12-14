// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::messages::{Content, InputMessage, Turn};
fn message(sender: String, sequence: u64, body: &str) -> InputMessage {
    InputMessage {
        id: Uuid::new_v4(),
        sequence,
        sender,
        content: Content {
            body: body.into(),
            attachments: vec![],
            references: vec![],
            in_reply_to: None,
            deadline_ms: None,
            reply_to: Default::default(),
        },
        truncated: false,
        routine_context: None,
    }
}
#[test]
fn text_history_only_from_the_selected_owner_and_bot() {
    let bot = Uuid::new_v4();
    let owner = Uuid::new_v4();
    let user = format!("person:{owner}");
    let mut d = Delivery {
        id: Uuid::new_v4(),
        turn: Turn {
            id: Uuid::new_v4(),
            session: Uuid::new_v4(),
            worker: Uuid::new_v4(),
            generation: 1,
        },
        context: vec![
            message(user.clone(), 1, "remember apple"),
            message(bot.to_string(), 2, "OK"),
        ],
        work: vec![message(user, 3, "which fruit?")],
        history_boundary: 2,
        older_history_available: false,
        uncertain: false,
        continuation: false,
        resume_accepted: vec![],
    };
    let thread = Uuid::new_v4();
    d.context[1].content.references = vec![json!({"kind":"reply","thread":thread})];
    assert!(project(&d, bot, owner, Uuid::new_v4()).is_none());
    assert_eq!(
        project(&d, bot, owner, thread).unwrap(),
        json!({"turn":d.turn.id,"history":[["user","remember apple"],["assistant","OK"]],"text":"which fruit?"})
    );
    for notice in ["session_setup_failed", "operation_applied"] {
        let mut receipt = message(bot.to_string(), 2, "");
        receipt.content.references = vec![json!({"notice":notice,"reference":"private-page"})];
        d.context.insert(1, receipt);
    }
    let value = project(&d, bot, owner, thread).unwrap();
    assert_eq!(
        value["history"],
        json!([["user", "remember apple"], ["assistant", "OK"]])
    );
    assert!(!value.to_string().contains("private-page"));
    let mut invalid = d.clone();
    invalid.context[1].content.body = "do not skip".into();
    assert!(project(&invalid, bot, owner, thread).is_none());
    invalid.context[1].content.body.clear();
    invalid.context[1].content.references = vec![json!({"notice":"unexpected"})];
    assert!(project(&invalid, bot, owner, thread).is_none());
    assert!(project(&d, bot, Uuid::new_v4(), thread).is_none());
    assert!(project(&d, Uuid::new_v4(), owner, thread).is_none());
    let mut retry = d.clone();
    retry.continuation = true;
    assert!(project(&retry, bot, owner, thread).is_none());
    let mut failure = message(bot.to_string(), 4, "");
    failure
        .content
        .references
        .push(json!({"notice":"session_setup_failed","detail":"private"}));
    retry.context.push(failure);
    retry
        .work
        .push(message(format!("person:{owner}"), 5, "second question"));
    let value = project(&retry, bot, owner, thread).unwrap();
    assert_eq!(value["text"], "which fruit?\n\nsecond question");
    assert!(!value.to_string().contains("private"));
    retry.uncertain = true;
    assert!(project(&retry, bot, owner, thread).is_none());
    retry.uncertain = false;
    retry.work[1].sender = bot.to_string();
    assert!(project(&retry, bot, owner, thread).is_none());
    d.uncertain = true;
    assert!(project(&d, bot, owner, thread).is_none());
    d.uncertain = false;
    d.context[0].content.attachments.push(json!("private"));
    assert!(project(&d, bot, owner, thread).is_none());
}
#[test]
fn owner_command_resolves_a_mention_and_requires_an_accepted_receipt() {
    let bot = Uuid::new_v4();
    let other = Uuid::new_v4();
    let owner = Uuid::new_v4();
    let thread = Uuid::new_v4();
    let mut d = Delivery {
        id: Uuid::new_v4(),
        turn: Turn {
            id: Uuid::new_v4(),
            session: Uuid::new_v4(),
            worker: Uuid::new_v4(),
            generation: 1,
        },
        context: vec![],
        work: vec![message(
            format!("person:{owner}"),
            1,
            &format!("Can you say hi to [[koru://bot/{other}#Grok%20Test]]?"),
        )],
        history_boundary: 0,
        older_history_available: false,
        uncertain: false,
        continuation: false,
        resume_accepted: vec![],
    };
    let source = d.work[0].id;
    let fake = |accepted: bool| -> peers::Call {
        Arc::new(move |raw| {
            let req: serde_json::Value = serde_json::from_slice(raw).unwrap();
            let args = &req["arguments"];
            match req["name"].as_str()? {
                "list_bots" if args.get("after").is_none() => Some(json!({
                    "items":[{"name":"Grok Test","id":owner}],"next":owner})),
                "list_bots" => {
                    assert_eq!(args["after"], json!(owner));
                    Some(json!({"items":[{"name":"Grok Test","id":other}],"next":null}))
                }
                "message_bot" => {
                    assert_eq!(
                        *args,
                        json!({"id":Uuid::new_v5(&source,b"koru/message_bot"),
                        "source_message":source,"to":other,"body":"Hi!"})
                    );
                    Some(if accepted {
                        json!({"status":"accepted","thread":Uuid::new_v4(),"message":Uuid::new_v4()})
                    } else {
                        json!({"status":"refused","code":"bot_chain_limit"})
                    })
                }
                _ => panic!(),
            }
        })
    };
    assert!(project(&d, bot, owner, thread).is_some());
    let send = peers::SendRequest::parse(&d).unwrap();
    assert!(send.send(&fake(true), bot).0);
    assert!(!send.send(&fake(false), bot).0);
    d.work[0].content.body = "Message Grok Test: hi".into();
    assert!(
        !peers::SendRequest::parse(&d)
            .unwrap()
            .send(&fake(true), bot)
            .0
    );
    d.work
        .push(message(other.to_string(), 2, "say hi to Grok Test"));
    assert!(project(&d, bot, owner, thread).is_none());
    assert!(peers::packet(&d, bot, thread).is_none());
    assert!(peers::SendRequest::parse(&d).is_none());
}

#[test]
fn stream_needs_a_matching_completion() {
    let mut reply = String::new();
    let id = Uuid::new_v4().to_string().parse().unwrap();
    assert!(decode(&mut reply, br#"{"complete":"no"}"#, id).is_err());
    for chunk in ["hello", " 🌍"] {
        let event = decode(
            &mut reply,
            json!({"delta":chunk}).to_string().as_bytes(),
            id,
        )
        .unwrap();
        assert!(
            matches!(event,AgentEvent::MessageDelta{turn_id,text} if turn_id==id && text==chunk)
        );
    }
    assert!(decode(&mut reply, br#"{"complete":"hello"}"#, id).is_err());
    assert!(
        matches!(decode(&mut reply,r#"{"complete":"hello 🌍"}"#.as_bytes(),id),Ok(AgentEvent::TurnCompleted{turn_id}) if turn_id==id)
    );
}
