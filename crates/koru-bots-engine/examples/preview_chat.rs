// SPDX-License-Identifier: MPL-2.0
//! Explicit operator smoke check. The fixed synthetic identities must be
//! connected to an offline echo guest. No local provider fallback.
#[cfg(not(windows))]
fn main() {
    panic!("Windows preview only")
}
#[cfg(windows)]
use koru_bots_engine::{messages, questions};
#[cfg(windows)]
#[path = "../src/bot_worker/runtime/preview.rs"]
mod preview;
#[cfg(windows)]
fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [] => run(0x44, 0x66, "", false, 0),
        [mode] if matches!(mode.as_str(), "paired" | "shared" | "rejoined") => {
            std::thread::scope(|scope| {
                let shared = mode != "paired";
                // After returning and rejoining Alpha, only Alpha starts at one.
                let previous = if mode == "rejoined" { 2 } else { 0 };
                scope.spawn(move || run(0x44, 0x66, "alpha ", shared, 0));
                scope.spawn(move || run(0x77, 0x88, "beta ", shared, previous));
                if shared {
                    scope.spawn(move || run(0x99, 0xbb, "gamma ", true, previous));
                }
            })
        }
        _ => panic!("expected no arguments, paired, shared or rejoined"),
    }
}

#[cfg(windows)]
fn run(bot_byte: u8, thread_byte: u8, label: &'static str, shared: bool, previous: u64) {
    use koru_bots_engine::{Error, bot_database::BotDatabase, sessions::*};
    use koru_session_protocol::{AgentEvent, DelegationLaunch, SessionId};
    use koru_session_runtime::providers::*;
    use messages::*;
    use std::{
        sync::{Arc, Mutex},
        time::{Duration, Instant},
    };
    use uuid::Uuid;
    let owner = Uuid::from_bytes([0x11; 16]);
    let bot = Uuid::from_bytes([bot_byte; 16]);
    let thread = Uuid::from_bytes([thread_byte; 16]);
    let worker = Uuid::new_v4();
    struct Deny;
    impl ManagedProviderFactory for Deny {
        fn create(&self, _: ManagedProviderRequest) -> Result<ManagedProvider, ProviderFailure> {
            panic!("unexpected local provider")
        }
    }
    struct Probe {
        label: &'static str,
        worker: Uuid,
        human: String,
        bot: Uuid,
        round: u64,
        previous: u64,
        result: Mutex<(usize, String)>,
    }
    impl Port for Probe {
        fn context(&self, _: Uuid) -> Result<Context, Error> {
            Ok(Context {
                launch: None,
                limit: None,
                role: None,
                knowledge: vec![],
                memory: None,
            })
        }
        fn credential(&self, _: Uuid, _: Uuid) -> Result<SessionGrant, Error> {
            let session = SessionId::mint();
            Ok(SessionGrant {
                session,
                launch: DelegationLaunch {
                    model: None,
                    mcp_endpoint: "http://127.0.0.1:1/mcp".parse().unwrap(),
                    credential: Some(session.to_string().parse().unwrap()),
                    tools: Default::default(),
                    resume: None,
                    children_allowed: false,
                },
            })
        }
        fn claim(
            &self,
            thread: Uuid,
            session: Uuid,
            resume: Resume,
            _: usize,
        ) -> Result<Option<Delivery>, Error> {
            assert!(matches!(resume, Resume::Rebuilt));
            let message = |sequence, sender, body: &str| InputMessage {
                id: Uuid::new_v4(),
                sequence,
                sender,
                content: Content {
                    body: body.to_owned(),
                    attachments: vec![],
                    references: vec![],
                    in_reply_to: None,
                    deadline_ms: None,
                    reply_to: Default::default(),
                },
                truncated: false,
                routine_context: None,
            };
            let mut context = vec![
                message(1, self.human.clone(), "Remember apple."),
                message(2, self.bot.to_string(), "OK"),
            ];
            if self.round == 2 {
                context.push(message(
                    3,
                    self.human.clone(),
                    &format!("{}probe 1", self.label),
                ));
                context.push(message(
                    4,
                    self.bot.to_string(),
                    &format!("Offline echo {} · {}probe 1", self.previous + 1, self.label),
                ));
            }
            for reply in context
                .iter_mut()
                .filter(|msg| msg.sender == self.bot.to_string())
            {
                reply
                    .content
                    .references
                    .push(serde_json::json!({"kind":"reply","thread":thread}));
            }
            Ok(Some(Delivery {
                id: Uuid::new_v4(),
                turn: Turn {
                    id: Uuid::new_v4(),
                    session,
                    worker: self.worker,
                    generation: self.round,
                },
                history_boundary: self.round * 2,
                context,
                work: vec![message(
                    2 * self.round + 1,
                    self.human.clone(),
                    &format!("{}probe {}", self.label, self.round),
                )],
                older_history_available: false,
                continuation: false,
                uncertain: false,
                resume_accepted: vec![],
            }))
        }
        fn accepted(&self, _: Turn, _: Uuid) -> Result<(), Error> {
            Ok(())
        }
        fn unknown(&self, _: Turn, _: Uuid) -> Result<(), Error> {
            Err(Error::EngineUnavailable)
        }
        fn event(&self, _: Turn, event: &AgentEvent) -> Result<(), Error> {
            let mut result = self.result.lock().unwrap();
            match event {
                AgentEvent::TurnStarted { .. } => {
                    assert_eq!(result.0, 0);
                    result.0 = 1;
                }
                AgentEvent::MessageDelta { text, .. } => {
                    assert!(result.0 > 0);
                    result.0 += 1;
                    result.1.push_str(text);
                }
                AgentEvent::TurnCompleted { .. } => assert_eq!(result.0, 3),
                _ => {}
            }
            Ok(())
        }
        fn publish(&self, _: Turn, _: Uuid, body: String, _: RunStats) -> Result<(), Error> {
            let mut result = self.result.lock().unwrap();
            assert_eq!(result.1, body);
            assert_eq!(
                body,
                format!(
                    "Offline echo {} · {}probe {}",
                    self.previous + self.round,
                    self.label,
                    self.round
                )
            );
            assert_eq!(result.0, 3);
            result.0 = 4;
            Ok(())
        }
        fn retired(&self, _: Turn, _: Option<RunStats>) -> Result<(), Error> {
            Ok(())
        }
    }
    let mut pool = Pool::new(worker, BotDatabase::in_memory().unwrap()).unwrap();
    for round in 1..=2 {
        let dir = std::env::current_exe()
            .expect("current_exe")
            .parent()
            .expect("exe dir")
            .to_path_buf();
        let placement = preview::placement_in_dir(&dir, bot).expect("invalid placement");
        let ticket = placement.ticket.as_ref().expect("missing fixture route");
        assert!(
            ticket.owner == owner
                && ticket.thread == thread
                && ticket.paired() == (!label.is_empty() && !shared)
                && (!shared || ticket.route().remote)
        );
        let port = Arc::new(Probe {
            label,
            previous,
            worker,
            human: format!("person:{owner}"),
            bot,
            round,
            result: Default::default(),
        });
        pool.admit(Start {
            thread,
            worker,
            fresh: false,
            fresh_before_ms: None,
            request: ManagedProviderRequest {
                provider: "grok".parse().unwrap(),
                executable: Default::default(),
                working_directory: Default::default(),
                delegation: None,
                selection: None,
                mcp_servers: vec![],
                questions: false,
                account: None,
            },
            factory: preview::wrap(Arc::new(Deny), None, bot, thread, Ok(placement), None, None),
            port: port.clone(),
        })
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            if let Some(f) = pool.finished().pop() {
                assert!(f.retired);
                f.result.unwrap();
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(port.result.lock().unwrap().0, 4);
        println!(
            "{label}Turn {round} passed with two streamed chunks and one matching publication."
        );
    }
}
