// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::messages::{Content, InputMessage, Turn};

fn route(bot: u8, thread: u8, key: &str) -> Ticket {
    let bot = Uuid::from_bytes([bot; 16]);
    let bytes = serde_json::to_vec(&json!({
        "owner": Uuid::from_bytes([0x11; 16]), "bot": bot,
        "thread": Uuid::from_bytes([thread; 16]),
        "provider": "grok", "model": "default", "port": 32145, "key": key,
        "remote": key.starts_with("a3700001")
    }))
    .unwrap();
    assert!(Ticket::decode(Uuid::new_v4(), &bytes).is_err());
    Ticket::decode(bot, &bytes).unwrap()
}

#[test]
fn independent_chat_needs_a_matching_private_conversation_and_an_isolated_guest() {
    let mut t = route(1, 2, &format!("a3700001{}", "a".repeat(56)));
    let side = Uuid::new_v4();
    let binding = Some(Conversation::Private(t.owner, t.thread));
    t.chat_models = true;
    assert!(t.owner_chat(t.bot, t.thread, None));
    assert!(!t.owner_chat(t.bot, side, binding));
    t.chat_threads = true;
    assert!(t.owner_chat(t.bot, side, binding));
    t.chat_threads = false;
    for provider in ["claude", "codex"] {
        t.provider = provider.into();
        assert!(t.owner_chat(t.bot, side, binding));
        assert!(!t.owner_chat(t.bot, side, None));
        assert!(!t.owner_chat(
            t.bot,
            side,
            Some(Conversation::Private(Uuid::new_v4(), t.thread))
        ));
        assert!(!t.owner_chat(
            t.bot,
            side,
            Some(Conversation::Private(t.owner, Uuid::new_v4()))
        ));
        assert!(!t.owner_chat(Uuid::new_v4(), side, binding));
    }
}

#[test]
fn cloud_chat_accepts_bound_starting_siblings_but_never_dials_them() {
    let live = route(1, 2, &format!("a3700001{}", "a".repeat(56)));
    let pending = |n, owner, thread| {
        let bot = Uuid::from_bytes([n; 16]);
        let data = serde_json::to_vec(&json!({"bot": bot, "thread": thread, "owner": owner,
            "state": "starting", "remote": true}))
        .unwrap();
        assert!(Ticket::decode(bot, &data).is_err());
        assert!(Route::starting(live.bot, &data).is_none());
        Route::starting(bot, &data).unwrap()
    };
    let next = pending(3, live.owner, Uuid::new_v4());
    let allowed = |host, other: Route| {
        unique_route(
            &live,
            host,
            [live.bot, next.bot, other.bot]
                .into_iter()
                .map(|bot| Ok(format!("vm-{}.json", bot.simple()).into())),
            |bot| Some(if bot == next.bot { next } else { other }),
        )
        .is_ok()
    };
    let third = pending(4, live.owner, Uuid::new_v4());
    assert!(allowed(Host::Shared, third));
    assert!(!allowed(Host::Single, third));
    assert!(!allowed(Host::Shared, pending(4, live.owner, next.thread)));
    assert!(!allowed(
        Host::Shared,
        pending(4, Uuid::new_v4(), third.thread)
    ));
}

#[test]
fn legacy_auth_requires_a_single_unambiguous_placement() {
    let old = route(0x44, 0x66, &"a".repeat(64));
    let paired = route(0x44, 0x66, &format!("b11a0001{}", "a".repeat(56)));
    let alpha = format!("vm-{}.json", old.bot.simple());
    let beta = format!("vm-{}.json", Uuid::new_v4().simple());
    let allowed = |ticket: &Ticket, names: &[&str]| {
        unique_route(
            ticket,
            Host::Absent,
            names.iter().map(|s| Ok((*s).into())),
            |bot| {
                Some(
                    Ticket {
                        bot,
                        key: format!("b11a0001{}", "b".repeat(56)),
                        thread: Uuid::new_v4(),
                        port: 32146,
                        ..ticket.clone()
                    }
                    .route(),
                )
            },
        )
        .is_ok()
    };
    assert!(allowed(&old, &[&alpha, "koru.exe", "vm-preview.lock"]));
    assert!(!allowed(&old, &[&alpha, &beta]));
    assert!(allowed(&paired, &[&beta, &alpha]));
    for t in [old, paired] {
        assert!(!allowed(&t, &[&beta]));
        assert!(!allowed(&t, &[&alpha, &alpha.to_ascii_uppercase()]));
    }
}

#[test]
fn one_bound_remote_per_owner_can_coexist_with_one_existing_local_operator() {
    let remote = route(0x44, 0x66, &format!("a3700001{}", "a".repeat(56)));
    let mut local = route(0x77, 0x88, &"b".repeat(64));
    local.port += 1;
    let proof = remote
        .proof(b"worker", &Uuid::from_bytes([b'c'; 16]), &[b'n'; 32])
        .finalize()
        .into_bytes();
    assert_eq!(
        format!("{proof:x}"),
        "23e28d4afece6f78b6c57b20e122a1139f541a603f76b11e2a26e2d057bbaec3"
    );
    let allowed = |a: &Ticket, b: &Ticket| {
        unique_route(
            a,
            Host::Single,
            [a, b]
                .into_iter()
                .map(|t| Ok(format!("vm-{}.json", t.bot.simple()).into())),
            |_| Some(b.route()),
        )
        .is_ok()
    };
    assert!(allowed(&remote, &local) && allowed(&local, &remote));
    for bad in [
        Ticket {
            owner: Uuid::new_v4(),
            ..local.clone()
        },
        Ticket {
            thread: remote.thread,
            ..local.clone()
        },
        Ticket {
            port: remote.port,
            ..local.clone()
        },
        Ticket {
            remote: true,
            ..local.clone()
        },
        Ticket {
            key: format!("b11a0001{}", "a".repeat(56)),
            ..local.clone()
        },
    ] {
        assert!(!allowed(&remote, &bad));
    }
}

#[test]
fn shared_admission_checks_every_sibling_before_chat_or_routine_dispatch() {
    let make = |n: u8| {
        let mut t = route(n, n + 10, &format!("a3700001{n:056x}"));
        t.port += n as u16;
        t
    };
    let mut local = route(5, 15, &"b".repeat(64));
    local.port += 5;
    let slots = [make(1), make(2), make(3), make(6), make(7), local];
    let valid = |routes: &[Ticket], host| {
        routes.iter().all(|target| {
            unique_route(
                target,
                host,
                routes
                    .iter()
                    .rev()
                    .map(|t| Ok(format!("vm-{}.json", t.bot.simple()).into())),
                |bot| routes.iter().find(|t| t.bot == bot).map(Ticket::route),
            )
            .is_ok()
        })
    };
    assert!(valid(&slots, Host::Shared));
    assert!(valid(&slots[1..], Host::Shared));
    assert!(!valid(&slots, Host::Single));
    assert!(!valid(&slots, Host::Invalid));
    assert!(!valid(&slots[..1], Host::Invalid));
    assert!(valid(&slots[5..], Host::Absent));
    for replacement in [
        make(4),
        slots[1].clone(),
        Ticket {
            key: slots[1].key.clone(),
            ..slots[2].clone()
        },
        Ticket {
            thread: slots[1].thread,
            ..slots[2].clone()
        },
        Ticket {
            owner: Uuid::new_v4(),
            ..slots[2].clone()
        },
        Ticket {
            port: slots[1].port,
            ..slots[2].clone()
        },
    ] {
        let mut bad = slots.clone();
        if replacement.bot == make(4).bot {
            bad[5] = replacement;
        } else {
            bad[2] = replacement;
        }
        assert!(!valid(&bad, Host::Shared));
    }
}

#[test]
fn paired_proof_binds_both_directions_to_the_owner_bot_and_thread() {
    let secret = format!("b11a0001{}", "a".repeat(56));
    let alpha = route(0x44, 0x66, &secret);
    let beta = route(0x77, 0x88, &secret);
    let challenge = Uuid::from_bytes([2; 16]);
    let nonce = [3; 32];
    let proof = alpha
        .proof(b"operator", &challenge, &nonce)
        .finalize()
        .into_bytes();
    assert_eq!(
        format!("{proof:x}"),
        "244bc9dfcb96a368530c10518e242bdfbe94d2df2ba06ebfcd2e40f16687b28e"
    );
    for changed in [
        Ticket {
            bot: beta.bot,
            ..alpha.clone()
        },
        Ticket {
            thread: beta.thread,
            ..alpha.clone()
        },
        Ticket {
            owner: Uuid::new_v4(),
            ..alpha.clone()
        },
        beta,
    ] {
        for side in [b"operator".as_slice(), b"worker", b"routine"] {
            let mac = alpha
                .proof(side, &challenge, &nonce)
                .finalize()
                .into_bytes();
            assert!(
                changed
                    .proof(side, &challenge, &nonce)
                    .verify_slice(&mac)
                    .is_err()
            );
        }
    }
    let legacy = route(0x44, 0x66, &"a".repeat(64));
    let legacy_proof = |key: &str| {
        let mut mac = Hmac::<Sha256>::new_from_slice(key.as_bytes()).unwrap();
        mac.update(b"operator");
        mac.update(challenge.as_bytes());
        mac.update(&nonce);
        mac.finalize().into_bytes()
    };
    assert!(
        alpha
            .proof(b"operator", &challenge, &nonce)
            .verify_slice(&legacy_proof(&secret))
            .is_err()
    );
    legacy
        .proof(b"operator", &challenge, &nonce)
        .verify_slice(&legacy_proof(&legacy.key))
        .unwrap();
}

#[test]
fn stale_and_revoked_routes_stop_before_the_prompt() {
    struct Wire {
        input: std::io::Cursor<Vec<u8>>,
        sent: Vec<u8>,
    }
    impl Read for Wire {
        fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
            self.input.read(bytes)
        }
    }
    impl Write for Wire {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.sent.write(bytes)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let ticket = route(0x44, 0x66, &format!("b11a0001{}", "b".repeat(56)));
    let nonce = [5; 32];
    let fresh = Uuid::new_v4();
    let mac = ticket
        .proof(b"operator", &fresh, &nonce)
        .finalize()
        .into_bytes();
    for (challenge, ready, accepts, bytes) in [
        (Uuid::new_v4(), 1, false, 16),
        (fresh, 0, false, 48),
        (fresh, 1, true, 48),
    ] {
        let mut wire = Wire {
            input: std::io::Cursor::new([&nonce[..], &mac[..], &[ready]].concat()),
            sent: Vec::new(),
        };
        assert_eq!(
            handshake(&mut wire, &ticket, b"worker", challenge).is_ok(),
            accepts
        );
        assert_eq!(wire.sent.len(), bytes);
    }
}

#[test]
fn vm_review_round_trip_preserves_stream_and_matches_turn_and_nonce() {
    for (provider, tool) in [
        ("grok", "user-Treg-my_tools"),
        ("codex", "Provider.codex_apps.drive_read"),
        ("claude", "Provider.claude_ai_Drive__read"),
    ] {
        review_round_trip(provider, tool);
    }
}

fn review_round_trip(provider: &str, tool: &str) {
    use std::io::{BufRead, BufReader};
    let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let socket = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (mut operator, _) = listener.accept().unwrap();
    let timeout = Duration::from_secs(2);
    operator.set_read_timeout(Some(timeout)).unwrap();
    let thread = Uuid::new_v4();
    let bot = Uuid::new_v4();
    let turn = AgentTurnId::mint();
    let mut guest = Guest {
        root: None,
        owner_chat: true,
        room: false,
        chat_model: None,
        full_access: Box::new(|| false),
        socket: Some(socket),
        ticket: Ticket {
            chat_threads: false,
            chat_models: false,
            remote: false,
            treg: false,
            light: false,
            provider: provider.into(),
            bot,
            thread,
            owner: Uuid::new_v4(),
            model: "default".into(),
            port: 0,
            key: String::new(),
        },
        call: None,
        outbound: None,
        announced: false,
        bot,
        thread,
        caps: None,
        turn: Some(turn),
        started: true,
        deadline: Instant::now() + timeout,
        partial: Vec::new(),
        reply: String::new(),
        approval: None,
        resolution: None,
        done: false,
    };
    writeln!(operator, "{}", json!({"delta":"Checking. "})).unwrap();
    assert!(matches!(
        guest.next_event(timeout).unwrap(),
        Some(AgentEvent::MessageDelta { .. })
    ));
    // Full access answers exactly the guest nonce without emitting a card.
    // Changing back to Ask first must affect the very next tool in this turn.
    guest.full_access = Box::new(|| true);
    let nonce = Uuid::new_v4();
    writeln!(
        operator,
        "{}",
        json!({"approval":{"nonce":nonce,"tool":tool}})
    )
    .unwrap();
    assert!(guest.next_event(timeout).unwrap().is_none());
    let mut line = String::new();
    BufReader::new(&operator).read_line(&mut line).unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&line).unwrap(),
        json!({"turn":turn.to_string(),"nonce":nonce,"allow":true})
    );
    assert!(guest.approval.is_none());
    guest.full_access = Box::new(|| false);
    for allow in [false, true] {
        let nonce = Uuid::new_v4();
        writeln!(
            operator,
            "{}",
            json!({"approval":{"nonce":nonce,"tool":tool}})
        )
        .unwrap();
        let Some(AgentEvent::ApprovalRequired {
            approval_id,
            choices,
            ..
        }) = guest.next_event(timeout).unwrap()
        else {
            panic!()
        };
        let choice = choices.iter().find(|c| c.intent.grants() == allow).unwrap();
        guest
            .answer_approval(approval_id, choice.intent.decision(), Some(choice.id))
            .unwrap();
        assert!(
            guest
                .answer_approval(approval_id, choice.intent.decision(), Some(choice.id))
                .is_err()
        );
        let mut line = String::new();
        BufReader::new(&operator).read_line(&mut line).unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&line).unwrap(),
            json!({"turn":turn.to_string(),"nonce":nonce,"allow":allow})
        );
        assert!(matches!(guest.next_event(timeout).unwrap(),
            Some(AgentEvent::ApprovalResolved{approval_id:id,..}) if id==approval_id));
    }
    writeln!(operator, "{}", json!({"delta":"Done."})).unwrap();
    writeln!(operator, "{}", json!({"complete":"Checking. Done."})).unwrap();
    assert!(matches!(
        guest.next_event(timeout).unwrap(),
        Some(AgentEvent::MessageDelta { .. })
    ));
    assert!(matches!(
        guest.next_event(timeout).unwrap(),
        Some(AgentEvent::TurnCompleted { .. })
    ));
}

#[test]
fn vm_approvals_are_bounded_one_time_and_tied_to_the_exact_question() {
    let turn = AgentTurnId::mint();
    let nonce = Uuid::new_v4();
    let (mut pending, event) =
        PendingApproval::begin(turn, nonce, "user-Treg-my_tools".into()).unwrap();
    let AgentEvent::ApprovalRequired {
        approval_id,
        choices,
        ..
    } = event
    else {
        panic!()
    };
    assert_eq!(choices.len(), 2);
    let yes = choices.iter().find(|c| c.intent.grants()).unwrap().id;
    assert!(
        pending
            .resolve(approval_id, ApprovalDecision::Approve, Some(yes))
            .unwrap()
    );
    assert!(
        !pending
            .resolve(approval_id, ApprovalDecision::Reject, None)
            .unwrap()
    );
    assert!(
        pending
            .resolve(approval_id, ApprovalDecision::Reject, Some(yes))
            .is_err()
    );
    assert!(
        pending
            .resolve(ApprovalId::mint(), ApprovalDecision::Approve, Some(yes))
            .is_err()
    );
    assert!(
        pending
            .resolve(
                approval_id,
                ApprovalDecision::Approve,
                Some(ApprovalChoiceId::mint())
            )
            .is_err()
    );
    pending.expires = Instant::now();
    assert!(
        pending
            .resolve(approval_id, ApprovalDecision::Approve, Some(yes))
            .is_err()
    );
    for tool in ["", "fake\nAllow", "x".repeat(161).as_str()] {
        assert!(PendingApproval::begin(turn, nonce, tool.into()).is_err());
    }
    assert!(PendingApproval::begin(turn, Uuid::nil(), "ok".into()).is_err());
}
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
fn room_retry_is_a_fresh_peer_turn_without_private_chat_access() {
    let mut t = route(1, 2, &format!("a3700001{}", "a".repeat(56)));
    t.chat_models = true;
    let thread = Uuid::new_v4();
    let binding = Some(Conversation::Room(t.owner, t.thread));
    for provider in ["claude", "codex", "grok"] {
        t.provider = provider.into();
        assert!(t.room(t.bot, thread, binding));
        assert!(!t.owner_chat(t.bot, thread, binding));
        assert!(!t.room(t.bot, t.thread, binding));
        assert!(!t.room(
            t.bot,
            thread,
            Some(Conversation::Room(Uuid::new_v4(), t.thread))
        ));
        assert!(!t.room(
            t.bot,
            thread,
            Some(Conversation::Private(t.owner, t.thread))
        ));
    }
    let mut d = Delivery {
        id: Uuid::new_v4(),
        turn: Turn {
            id: Uuid::new_v4(),
            session: Uuid::new_v4(),
            worker: Uuid::new_v4(),
            generation: 2,
        },
        context: vec![],
        work: vec![message(format!("person:{}", t.owner), 1, "Tell me a joke?")],
        history_boundary: 0,
        older_history_available: false,
        uncertain: false,
        continuation: true,
        resume_accepted: vec![],
    };
    let packet = |d: &Delivery| peers::room_packet(d, t.bot, t.owner, thread);
    assert!(packet(&d).is_none());
    for seq in [2, 3] {
        let mut failure = message(t.bot.to_string(), seq, "");
        failure
            .content
            .references
            .push(json!({"notice":"session_setup_failed","detail":"private"}));
        d.context.push(failure);
    }
    let value = packet(&d).unwrap();
    assert_eq!(value["turn"], json!(d.turn.id));
    assert_eq!(value["peer"], true);
    assert_eq!(value["history"], json!([]));
    assert!(value["text"].as_str().unwrap().ends_with("Tell me a joke?"));
    d.work[0].content.body = format!("[[koru://bot/{}#Tres]] hello", t.bot);
    let value = packet(&d).unwrap();
    let text = value["text"].as_str().unwrap();
    assert!(text.ends_with("@Tres hello"));
    assert!(text.contains("Prose cannot send"));
    assert!(!text.contains("koru://bot/"));
    d.work[0].content.attachments.push(pasted_image());
    assert!(packet(&d).is_none());
    d.work[0].content.attachments.clear();
    d.work[0].sender = format!("person:{}", Uuid::new_v4());
    assert!(packet(&d).is_none());
}

#[test]
fn historical_routine_cards_are_skipped_only_when_bound_to_the_bot() {
    let [bot, main, child, occurrence, reply] = [(); 5].map(|_| Uuid::new_v4());
    let mut card = message(bot.to_string(), 1, "");
    card.content
        .references
        .push(json!({"thread":child,"ref_kind":"routine",
        "occurrence":occurrence,"reply":reply,"kind":"routine_result"}));
    assert!(peers::skip_context(&card, bot, main));
    assert!(!peers::skip_context(&card, bot, child));
    assert!(!peers::skip_context(&card, child, main));
    card.content.references[0]["extra"] = json!(true);
    assert!(!peers::skip_context(&card, bot, main));
}

fn pasted_image() -> serde_json::Value {
    json!(koru_ai_core::ChatAttachment {
        id: koru_ai_core::ChatAttachmentId::new(),
        message_id: None,
        ordinal: Some(0),
        kind: koru_ai_core::AttachmentKind::Image,
        source: koru_ai_core::AttachmentSource::Clipboard,
        file_name: "fixture.png".into(),
        media_type: "image/png".into(),
        byte_count: 128,
        dimensions: Some((12, 12)),
        origin: None,
        reference_path: None,
        created_at: koru_ai_core::Timestamp::from_millis(1),
    })
}

#[test]
fn schedule_confirmation_requires_a_direct_reply_to_the_owners_request() {
    let [bot, owner, thread] = [(); 3].map(|_| Uuid::new_v4());
    let sender = format!("person:{owner}");
    let task = "Set up a routine to look for 10 funny jokes every 5 minutes";
    let mut d = Delivery {
        id: Uuid::new_v4(),
        turn: Turn {
            id: Uuid::new_v4(),
            session: Uuid::new_v4(),
            worker: Uuid::new_v4(),
            generation: 1,
        },
        context: vec![
            message(sender.clone(), 1, task),
            message(bot.to_string(), 2, task),
        ],
        work: vec![message(sender.clone(), 4, "let's do this")],
        history_boundary: 2,
        older_history_available: false,
        uncertain: false,
        continuation: false,
        resume_accepted: vec![],
    };
    let text = |d: &Delivery| project(d, bot, owner, thread).unwrap()["text"].clone();
    assert_eq!(text(&d), "let's do this");
    d.work[0].content.in_reply_to = Some(d.context[1].id);
    assert_eq!(text(&d), "let's do this");
    d.work[0].content.in_reply_to = Some(d.context[0].id);
    assert_eq!(text(&d), task);
    d.context[0].content.attachments.push(pasted_image());
    assert_eq!(text(&d), "let's do this");
    d.context[0].content.attachments.clear();
    d.work[0].content.body = "let’s do this!".into();
    assert_eq!(text(&d), task);
    let mut previous = message(sender.clone(), 3, "let's do this");
    previous.content.in_reply_to = Some(d.context[0].id);
    d.context.push(previous);
    assert_eq!(text(&d), task);
    d.context.pop();
    d.context.push(message(sender, 3, "cancel that"));
    assert_eq!(text(&d), "let’s do this!");
    d.context.pop();
    d.context[0].content.body = "Set up the routine to run every 5 minutes".into();
    assert_eq!(text(&d), "let’s do this!");
    d.context[0].content.body = "Tell me a joke every 5 minutes".into();
    assert_eq!(text(&d), "let’s do this!");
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
    let mut linked = d.clone();
    let mut link = message(format!("person:{owner}"), 3, "");
    link.content.references = vec![json!({"thread":Uuid::new_v4()})];
    linked.context.push(link);
    linked.history_boundary = 3;
    linked.work[0].sequence = 4;
    assert_eq!(
        project(&linked, bot, owner, thread),
        project(&d, bot, owner, thread)
    );
    linked.context[2].content.references[0]["extra"] = json!(true);
    assert!(project(&linked, bot, owner, thread).is_none());
    // The first local Codex reply can resolve the default model before
    // the move. The recorded change must stay in the local timeline.
    let mut moved = d.clone();
    let mut change = message(bot.to_string(), 3, "");
    change.content.references = vec![json!({
        "notice":"model_switched","from":"default","to":"gpt-test"
    })];
    moved.context.push(change);
    moved.history_boundary = 3;
    moved.work[0].sequence = 4;
    assert_eq!(
        project(&moved, bot, owner, thread),
        project(&d, bot, owner, thread)
    );
    moved.continuation = true;
    assert!(project(&moved, bot, owner, thread).is_none());
    moved.continuation = false;
    moved.context[2].sender = format!("person:{owner}");
    assert!(project(&moved, bot, owner, thread).is_none());
    let mut steering = d.clone();
    let previous = Uuid::new_v4();
    let mut stop = message(bot.to_string(), 4, "");
    stop.content.references = vec![json!({"notice":"turn_stopped","turn":previous})];
    steering.context.push(stop);
    let correction = project(&steering, bot, owner, thread).unwrap();
    assert_eq!(correction["supersedes"], previous.to_string());
    assert_eq!(correction["text"], "which fruit?");
    steering.work[0].sequence = 5;
    assert!(
        project(&steering, bot, owner, thread)
            .unwrap()
            .get("supersedes")
            .is_none()
    );
    for notice in ["session_setup_failed", "operation_applied", "handoff_note"] {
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
    // ApprovalRequired leaves this empty history item even after expiry.
    let mut card = message(bot.to_string(), 2, "");
    card.content.references.push(json!({
        "notice":"question","question":Uuid::new_v4(),
        "prompt":{"kind":"approval","summary":"private tool","choices":[],"detail":"private details"}
    }));
    let mut after_permission = d.clone();
    after_permission.context.push(card.clone());
    assert_eq!(
        project(&after_permission, bot, owner, thread),
        Some(value.clone())
    );
    let mut decision = message(format!("person:{owner}"), 3, "");
    decision.content.references.push(json!({
        "question":card.content.references[0]["question"],
        "answer":{"kind":"approval","decision":"approve","choice":Uuid::new_v4()}
    }));
    after_permission.context.push(decision.clone());
    assert_eq!(project(&after_permission, bot, owner, thread), Some(value));
    after_permission.context.pop();
    let mut unmatched = d.clone();
    unmatched.context.push(decision);
    assert!(project(&unmatched, bot, owner, thread).is_none());
    after_permission.continuation = true;
    assert!(project(&after_permission, bot, owner, thread).is_none());
    after_permission.continuation = false;
    after_permission
        .context
        .last_mut()
        .unwrap()
        .content
        .references[0]["prompt"]["kind"] = json!("questions");
    assert!(project(&after_permission, bot, owner, thread).is_none());
    after_permission.context.pop();
    let mut question = card.clone();
    question.content.references[0]["prompt"] = json!({
        "kind":"questions", "blocking":true, "delivery":"in_turn",
        "questions":[{"id":"q","question":"private question"}]
    });
    let mut answered = d.clone();
    answered.context.push(question.clone());
    let mut answer = message(format!("person:{owner}"), 3, "");
    answer.content.references.push(json!({
        "question":question.content.references[0]["question"],
        "answer":{"kind":"questions","answers":null}
    }));
    answered.context.push(answer);
    assert_eq!(
        project(&answered, bot, owner, thread),
        project(&d, bot, owner, thread)
    );
    answered.context.last_mut().unwrap().content.references[0]["answer"] =
        json!({"kind":"approval","decision":"approve"});
    assert!(project(&answered, bot, owner, thread).is_none());
    card.sender = format!("person:{owner}");
    after_permission.context.push(card);
    assert!(project(&after_permission, bot, owner, thread).is_none());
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
    let mut pasted = d.clone();
    pasted.context[0].content.attachments.push(pasted_image());
    pasted.context[0].content.body = "private caption".into();
    pasted.work[0].content.body = "Can you access https://example.org/".into();
    let packet = project(&pasted, bot, owner, thread).unwrap();
    assert_eq!(packet["text"], pasted.work[0].content.body);
    assert_eq!(
        packet["history"][0],
        json!(["user", "[Earlier attachment kept on this device]"])
    );
    for secret in ["private caption", "fixture", "image/png"] {
        assert!(!packet.to_string().contains(secret));
    }
    pasted.work[0].content.attachments.push(pasted_image());
    assert!(project(&pasted, bot, owner, thread).is_none());
    d.context[0].content.attachments.push(json!("private"));
    assert!(project(&d, bot, owner, thread).is_none());
}
#[test]
fn room_owner_can_request_one_visible_handoff_and_only_inside_that_room() {
    let [bot, other, owner, thread] = [(); 4].map(|_| Uuid::new_v4());
    let text = format!(
        "[[koru://bot/{bot}#Claudio]] send a message to Tres, asking him to test Koru, each one should say hello"
    );
    let mut d = Delivery {
        id: Uuid::new_v4(),
        turn: Turn {
            id: Uuid::new_v4(),
            session: Uuid::new_v4(),
            worker: Uuid::new_v4(),
            generation: 1,
        },
        context: vec![],
        work: vec![message(format!("person:{owner}"), 1, &text)],
        history_boundary: 0,
        older_history_available: false,
        uncertain: false,
        continuation: false,
        resume_accepted: vec![],
    };
    let command = Uuid::new_v5(&d.work[0].id, b"koru/handoff_in_room");
    let request = peers::SendRequest::room(&d, bot, owner).unwrap();
    let fake = |member: bool, duplicate: bool, receipt: Uuid| -> peers::Call {
        Arc::new(move |raw| {
            let req: serde_json::Value = serde_json::from_slice(raw).unwrap();
            match req["name"].as_str()? {
                "list_bots" => Some(
                    json!({"items":[{"name":"Tres","id":other,"room_member":member},
                {"name":"Tres","id":Uuid::new_v4(),"room_member":duplicate}],"next":null}),
                ),
                "handoff_in_room" => {
                    assert!(member && !duplicate);
                    assert_eq!(
                        req["arguments"],
                        json!({"request_id":command,"to":other,
                    "body":"@Tres, test Koru, each one should say hello"})
                    );
                    Some(json!({"message":Uuid::new_v4(),"thread":receipt,"to":other}))
                }
                _ => panic!("never route a Room handoff privately"),
            }
        })
    };
    assert!(request.handoff(&fake(true, false, thread), bot, thread).0);
    assert!(!request.handoff(&fake(true, true, thread), bot, thread).0);
    assert!(!request.handoff(&fake(false, false, thread), bot, thread).0);
    assert!(!request.handoff(&fake(true, false, owner), bot, thread).0);
    assert!(peers::SendRequest::room(&d, other, owner).is_none());
    assert!(peers::SendRequest::room(&d, bot, other).is_none());
    d.continuation = true;
    assert!(peers::SendRequest::room(&d, bot, owner).is_none());
    d.continuation = false;
    for words in [
        "Message Tres: hello",
        "Please ask Tres to introduce yourself",
    ] {
        d.work[0].content.body = words.into();
        assert!(peers::SendRequest::room(&d, bot, owner).is_some());
    }
    for words in [
        "@Tres hello",
        "> Message Tres: hello",
        "Can we message Tres?",
        "Message Tres: ",
    ] {
        d.work[0].content.body = words.into();
        assert!(peers::SendRequest::room(&d, bot, owner).is_none());
    }
    d.work[0].content.body = text;
    d.work[0].sender = other.to_string();
    assert!(peers::SendRequest::room(&d, bot, owner).is_none());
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

#[test]
fn project_allows_older_history_available_and_trims_to_frame_budget() {
    let [bot, owner, thread] = [(); 3].map(|_| Uuid::new_v4());
    let user = format!("person:{owner}");
    let mut context = Vec::new();
    for seq in 1..=25u64 {
        let sender = if seq % 2 == 1 {
            user.clone()
        } else {
            bot.to_string()
        };
        context.push(message(sender, seq, &"x".repeat(4000)));
    }
    let delivery = Delivery {
        id: Uuid::new_v4(),
        turn: Turn {
            id: Uuid::new_v4(),
            session: Uuid::new_v4(),
            worker: Uuid::new_v4(),
            generation: 1,
        },
        context,
        work: vec![message(user, 26, "latest question")],
        history_boundary: 25,
        older_history_available: true,
        uncertain: false,
        continuation: false,
        resume_accepted: vec![],
    };
    let projected =
        project(&delivery, bot, owner, thread).expect("must project with older history");
    assert_eq!(projected["text"], "latest question");
    assert!(projected.to_string().len() <= 65536);
    let kept = projected["history"].as_array().unwrap();
    assert!(!kept.is_empty() && kept.len() < 25);
}

#[test]
fn guest_error_wire_codes_decode_backward_compatibly_and_classify_new_reasons() {
    for (wire, expected_reason, expected_diag) in [
        ("provider", "guest_provider", ProviderDiagnostic::Io),
        ("timeout", "guest_timeout", ProviderDiagnostic::Timeout),
        (
            "signin",
            "guest_signin",
            ProviderDiagnostic::AuthenticationRequired,
        ),
        ("interrupted", "guest_interrupted", ProviderDiagnostic::Io),
        (
            "rate_limit",
            "guest_rate_limit",
            ProviderDiagnostic::RateLimited,
        ),
        (
            "billing",
            "guest_billing",
            ProviderDiagnostic::QuotaExceeded,
        ),
        (
            "quota_exceeded",
            "guest_billing",
            ProviderDiagnostic::QuotaExceeded,
        ),
        (
            "overloaded",
            "guest_overloaded",
            ProviderDiagnostic::ProviderOverloaded,
        ),
        (
            "model_unavailable",
            "guest_model_unavailable",
            ProviderDiagnostic::ModelUnavailable,
        ),
    ] {
        let frame: Frame =
            serde_json::from_value(json!({ "error": wire })).expect("valid wire error frame");
        let Frame::Error(err) = frame else {
            panic!("expected Frame::Error for {wire}");
        };
        assert_eq!(err.classify(), (expected_reason, expected_diag));
    }
    // Unknown raw strings stay rejected at decode time.
    assert!(serde_json::from_value::<Frame>(json!({"error": "raw stderr text"})).is_err());
}

#[test]
fn optional_queue_position_frames_parse_non_terminally_and_reject_unknown_fields() {
    let turn_uuid = Uuid::new_v4();
    let turn_id: AgentTurnId = turn_uuid.to_string().parse().unwrap();

    // Stripped frame forwarded by route.py: {"queued": <u32>}
    let WireFrame::Standard(Frame::Queued(2)) =
        parse_wire_frame(br#"{"queued":2}"#).expect("valid stripped queue frame")
    else {
        panic!("expected Frame::Queued(2)");
    };
    assert!(matches!(
        queue_notice(turn_id, 2),
        AgentEvent::Notice { ref text, .. } if text.contains("Queued (#2)")
    ));

    let WireFrame::Standard(Frame::Queued(0)) =
        parse_wire_frame(br#"{"queued":0}"#).expect("valid promoted frame")
    else {
        panic!("expected Frame::Queued(0)");
    };
    assert!(matches!(
        queue_notice(turn_id, 0),
        AgentEvent::Notice { ref text, .. } if text.is_empty()
    ));

    // Bound check: > 1000 is rejected.
    assert!(parse_wire_frame(br#"{"queued":1001}"#).is_err());

    // Unstripped envelope with n + turn also remains accepted.
    let queued_one = format!(r#"{{"n":1,"turn":"{turn_uuid}","queued":1}}"#);
    let WireFrame::Queued(qf) = parse_wire_frame(queued_one.as_bytes()).expect("valid queue frame")
    else {
        panic!("expected WireFrame::Queued");
    };
    assert_eq!(qf.queued, 1);
    assert_eq!(qf.turn, Some(turn_uuid));
    assert!(matches!(
        queue_notice(turn_id, qf.queued),
        AgentEvent::Notice { ref text, .. } if text.contains("Queued (#1)")
    ));

    // Unknown extra fields remain strictly rejected.
    assert!(parse_wire_frame(br#"{"queued":1,"extra":"nope"}"#).is_err());
    let bad = format!(r#"{{"n":1,"turn":"{turn_uuid}","queued":1,"extra":"nope"}}"#);
    assert!(parse_wire_frame(bad.as_bytes()).is_err());
}

#[test]
fn native_pool_placement_and_auth_work_under_root_without_agent37_markers() {
    let root = tempfile::tempdir().unwrap();
    let state = koru_agent_accounts::cloud_routes::state_dir(root.path());
    fs::create_dir_all(&state).unwrap();

    // No ticket yet -> placement creates state dir, locks, and returns None.
    let bot = Uuid::from_bytes([0x44; 16]);
    let owner = Uuid::from_bytes([0x11; 16]);
    let thread = Uuid::from_bytes([0x66; 16]);
    assert!(placement(root.path(), bot).unwrap().ticket.is_none());

    // Bind a loopback listener performing the operator HMAC handshake.
    let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let key = format!("a3700001{}", "c".repeat(56));
    let ticket_bytes = serde_json::to_vec(&json!({
        "owner": owner,
        "bot": bot,
        "thread": thread,
        "provider": "claude",
        "model": "default",
        "port": port,
        "key": key,
        "remote": true,
        "chat_models": true,
    }))
    .unwrap();
    fs::write(
        state.join(format!("vm-{}.json", bot.simple())),
        &ticket_bytes,
    )
    .unwrap();

    // Zero agent37.* markers exist under `state` — Pool mode must succeed natively.
    let placed = placement(root.path(), bot).unwrap();
    let ticket = placed.ticket.clone().expect("native pool ticket");
    assert!(ticket.remote && ticket.chat_models);

    let expected = ticket.clone();
    let server = std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().unwrap();
        let mut challenge = [0u8; 16];
        sock.read_exact(&mut challenge).unwrap();
        let challenge_id = Uuid::from_bytes(challenge);
        let nonce = [7u8; 32];
        let op_proof = expected
            .proof(b"operator", &challenge_id, &nonce)
            .finalize()
            .into_bytes();
        sock.write_all(&nonce).unwrap();
        sock.write_all(&op_proof).unwrap();
        let mut client_proof = [0u8; 32];
        sock.read_exact(&mut client_proof).unwrap();
        expected
            .proof(b"worker", &challenge_id, &nonce)
            .verify_slice(&client_proof)
            .unwrap();
        sock.write_all(&[1]).unwrap();
    });

    let _stream = authenticate(root.path(), &ticket, b"worker").unwrap();
    server.join().unwrap();
}
