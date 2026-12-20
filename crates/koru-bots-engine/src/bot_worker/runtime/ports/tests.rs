// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::{bot_worker::runtime::client::Request, sessions::Port as _};
use std::sync::mpsc;

fn fixture() -> (Port, mpsc::Receiver<Request>, Turn) {
    let (sender, receiver) = mpsc::sync_channel(8);
    let reservation = Reservation {
        key: crate::capacity::SessionKey {
            bot: Uuid::new_v4(),
            thread: Uuid::new_v4(),
        },
        session: Uuid::new_v4(),
        assignment: Uuid::new_v4(),
    };
    let turn = Turn {
        id: Uuid::new_v4(),
        generation: 1,
        worker: Uuid::new_v4(),
        session: reservation.session,
    };
    (
        Port::new(
            Client(sender),
            reservation,
            koru_ipc::Endpoint::for_service(koru_ipc::BOT_WORKSPACE, "internal-debug").unwrap(),
            "http://127.0.0.1:1/mcp".parse().unwrap(),
            Arc::new(door::http::Registry::default()),
            Arc::new(Mutex::new(BotDatabase::in_memory().unwrap())),
            Arc::new(super::super::paths::Paths::default()),
        ),
        receiver,
        turn,
    )
}

#[test]
fn assignment_instructions_are_separate_from_the_common_orientation() {
    let (port, _, _) = fixture();
    let common = port.instructions();
    assert!(port.assigned_instructions().is_none());
    let assigned = port.with_instructions(Default::default(), true);
    assert_eq!(assigned.instructions().text, common.text);
    assert_eq!(
        assigned.assigned_instructions().unwrap().text,
        koru_delegate_preamble::ASSIGNED_BUNDLED
    );
}

#[test]
fn lost_publish_reply_retries_the_exact_receipt_identity_and_content() {
    let (port, receiver, turn) = fixture();
    let command = Uuid::new_v4();
    let engine = std::thread::spawn(move || {
        let mut first = None;
        for attempt in 0..2 {
            let request = receiver.recv().unwrap();
            let Command::Publish {
                request: publish, ..
            } = request.command
            else {
                panic!("publish expected")
            };
            assert_eq!(publish.command, command);
            assert_eq!(publish.turn, turn);
            let bytes = serde_json::to_vec(&publish).unwrap();
            if let Some(first) = &first {
                assert_eq!(first, &bytes);
            } else {
                first = Some(bytes);
            }
            let reply = if attempt == 0 {
                Err(Error::EngineUnavailable)
            } else {
                Ok(Reply::Published(crate::messages::Published {
                    message: Uuid::new_v4(),
                    answered: 1,
                }))
            };
            request.reply.send(reply).unwrap();
        }
    });
    port.publish(turn, command, "durable answer".into(), Default::default())
        .unwrap();
    engine.join().unwrap();
}
#[test]
fn a_limited_refusal_returns_the_origin_and_workspace_without_changing_other_failures() {
    let reason = "This came from Scout and stays in Acme.";
    let value = limited_result(Err(Error::NotAllowed), Some(reason)).unwrap();
    assert_eq!(value["workspace_limit"], reason);
    assert_eq!(value["status"], "refused");
    assert_eq!(
        limited_result(Err(Error::StaleTurn), Some(reason)).err(),
        Some(Error::StaleTurn)
    );
    assert_eq!(
        limited_result(Err(Error::NotAllowed), None).err(),
        Some(Error::NotAllowed)
    );
}

#[test]
fn retirement_retries_keep_the_final_stats_and_the_original_launch_account() {
    use super::super::{Entry, LaunchAccount, retire};
    let (port, receiver, turn) = fixture();
    let provenance = LaunchProvenance {
        provider: "codex".into(),
        account: LaunchAccount::Managed { id: "first".into() },
    };
    let port = Arc::new(port.with_provenance(provenance.clone()));
    let expected = provenance.clone();
    let engine = std::thread::spawn(move || {
        let request = receiver.recv().unwrap();
        assert!(matches!(request.command, Command::Claim {
            task:None,
            provenance: Some(p), ..
        } if p == expected));
        request.reply.send(Ok(Reply::Delivery(None))).unwrap();
    });
    port.claim(
        port.reservation.key.thread,
        turn.session,
        Resume::Rebuilt,
        65536,
    )
    .unwrap();
    engine.join().unwrap();
    let stats = RunStats {
        usage: Some(koru_session_protocol::AgentUsage {
            input_tokens: Some(25_000),
            ..Default::default()
        }),
        ..Default::default()
    };
    port.retired(turn, Some(stats.clone())).unwrap();
    let mut entry = Entry {
        reservation: port.reservation,
        port: Some(port.clone()),
        provenance: Some(provenance.clone()),
        finished: Some((Some(crate::configuration::SetupFailure::RunEnded), true)),
        failure_recorded: false,
        retry: Instant::now(),
    };
    let mut failures = 0;
    for success in [false, true] {
        assert_eq!(
            retire(&mut entry, |command| {
                match command {
                    Command::SetupFailed {
                        provenance: Some(p),
                        ..
                    } => {
                        assert_eq!(p, provenance);
                        failures += 1;
                        Ok(Reply::Done)
                    }
                    Command::Retired {
                        reservation,
                        turn: reported,
                        stats: report,
                    } => {
                        assert_eq!(reservation, port.reservation);
                        assert_eq!(reported, Some(turn));
                        assert_eq!(report.as_ref(), Some(&stats));
                        Ok(if success {
                            Reply::Done
                        } else {
                            Reply::Refused(Error::StorageUnavailable)
                        })
                    }
                    _ => panic!("unexpected command"),
                }
            })
            .unwrap(),
            success
        );
    }
    assert_eq!(failures, 1);
}

#[test]
fn retirement_is_local_until_the_manager_confirms_the_session_thread_ended() {
    let (port, receiver, turn) = fixture();
    port.retired(turn, None).unwrap();
    assert_eq!(port.turn(), Some(turn));
    assert!(matches!(
        receiver.try_recv(),
        Err(mpsc::TryRecvError::Empty)
    ));
}

#[test]
fn pending_context_retries_and_another_thread_is_rejected_locally() {
    let (port, receiver, _) = fixture();
    assert!(matches!(
        port.context(Uuid::new_v4()),
        Err(Error::NotAllowed)
    ));
    assert!(matches!(
        receiver.try_recv(),
        Err(mpsc::TryRecvError::Empty)
    ));
    let engine = std::thread::spawn(move || {
        for reply in [
            Reply::ContextPending,
            Reply::Context(sessions::Context {
                launch: None,
                limit: None,
                role: None,
                knowledge: vec![],
                memory: None,
            }),
        ] {
            let request = receiver.recv().unwrap();
            assert!(matches!(request.command, Command::Context { .. }));
            request.reply.send(Ok(reply)).unwrap();
        }
    });
    assert!(
        port.context(port.reservation.key.thread)
            .unwrap()
            .role
            .is_none()
    );
    engine.join().unwrap();
}
