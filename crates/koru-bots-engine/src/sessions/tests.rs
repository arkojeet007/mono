// SPDX-License-Identifier: MPL-2.0

use super::*;
use crate::{
    Database,
    messages::{Envelope, Person, ReplyTo},
};
use koru_session_protocol::{
    AgentTurnId, ApprovalChoiceId, ApprovalDecision, ApprovalId, ProviderResumeToken,
};
use koru_session_runtime::providers::*;
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

mod directed;
mod instructions;

#[derive(Clone, Copy)]
enum Steering {
    Accepted,
    Rejected,
    Lost,
}

#[derive(Clone, Default)]
struct Plan {
    probe_cleanup_failed: bool,
    native_images: bool,
    fail_resume: bool,
    lost: bool,
    fail_retirement: bool,
    /// Shutdown timed out, and the agent was terminated instead.
    ended_by_force: bool,
    /// The turn calls one tool and reports its usage before it answers.
    spend: bool,
    no_resume: bool,
    hold: bool,
    cancelled: bool,
    steering: Option<Steering>,
    unqualified_claude: bool,
    question: Option<bool>,
}
#[derive(Default)]
struct Records {
    folders: Vec<std::path::PathBuf>,
    page: Option<(Uuid, String)>,
    files: std::collections::BTreeMap<std::path::PathBuf, String>,
    observed: Vec<Option<String>>,
    private_history: std::collections::BTreeMap<String, String>,
    skills: Vec<Vec<String>>,
    attachment_counts: Vec<usize>,
    plans: VecDeque<Plan>,
    inputs: Vec<String>,
    /// Each turn's approval mode.
    modes: Vec<Option<String>>,
    histories: std::collections::BTreeMap<String, Vec<[u8; 32]>>,
    credentials: Vec<String>,
    starts: Vec<bool>,
    stopped: usize,
    steers: Vec<String>,
    answers: Vec<Vec<koru_session_protocol::QuestionAnswer>>,
}
struct Factory(Arc<Mutex<Records>>);
struct Wake;
impl ProviderWake for Wake {
    fn wake(&self) {}
}
impl ManagedProviderFactory for Factory {
    fn create(&self, request: ManagedProviderRequest) -> Result<ManagedProvider, ProviderFailure> {
        let mut records = self.0.lock().unwrap();
        records.folders.push(request.working_directory.clone());
        records.credentials.push(
            request
                .delegation
                .unwrap()
                .credential
                .unwrap()
                .as_str()
                .into(),
        );
        let plan = records.plans.pop_front().unwrap_or_default();
        if plan.probe_cleanup_failed {
            return Err(ProviderFailure::new(
                koru_session_protocol::ErrorCode::ProviderFailed,
                ProviderStage::Shutdown,
                ProviderDiagnostic::Io,
            ));
        }
        Ok(ManagedProvider {
            control: Box::new(Agent {
                records: self.0.clone(),
                plan,
                hashes: vec![],
                folder: request.working_directory,
                history: Uuid::new_v4().to_string(),
                events: VecDeque::new(),
                last_tool_bytes: None,
                caps: None,
                question: None,
            }),
            wake: Arc::new(Wake),
        })
    }
}
struct Agent {
    folder: std::path::PathBuf,
    records: Arc<Mutex<Records>>,
    plan: Plan,
    hashes: Vec<[u8; 32]>,
    history: String,
    events: VecDeque<AgentEvent>,
    last_tool_bytes: Option<u64>,
    caps: Option<AgentCapabilities>,
    question: Option<(
        koru_session_protocol::QuestionRequestId,
        AgentTurnId,
        Vec<koru_session_protocol::AgentQuestion>,
    )>,
}
fn failure() -> ProviderFailure {
    ProviderFailure::new(
        koru_session_protocol::ErrorCode::ProviderFailed,
        ProviderStage::Read,
        ProviderDiagnostic::UnexpectedExit,
    )
}
impl AgentControl for Agent {
    fn start(&mut self, start: AgentStart) -> Result<AgentCapabilities, ProviderFailure> {
        self.records
            .lock()
            .unwrap()
            .starts
            .push(start.resume.is_some());
        if start.resume.is_some() && self.plan.fail_resume {
            return Err(failure());
        }
        if let Some(token) = &start.resume {
            self.history = token.as_str().into();
            self.hashes = self
                .records
                .lock()
                .unwrap()
                .histories
                .get(&self.history)
                .cloned()
                .unwrap_or_default();
        }
        let caps = AgentCapabilities {
            provider: if self.plan.unqualified_claude {
                "claude"
            } else {
                "scripted"
            }
            .parse()
            .unwrap(),
            executable_version: if self.plan.unqualified_claude {
                "0.76.0"
            } else if self.plan.steering.is_some() {
                "steering-fixture"
            } else {
                "1"
            }
            .parse()
            .unwrap(),
            protocol_version: "1".parse().unwrap(),
            capabilities: koru_session_protocol::CapabilitySet::new(if self.plan.native_images {
                vec![
                    koru_session_protocol::capability::NATIVE_ATTACHMENT_DELIVERY
                        .parse()
                        .unwrap(),
                ]
            } else {
                vec![]
            }),
            delegation: DelegationFacts::undeclared(),
        };
        self.caps = Some(caps.clone());
        Ok(caps)
    }
    fn capabilities(&self) -> Option<&AgentCapabilities> {
        self.caps.as_ref()
    }
    fn submit(&mut self, input: AgentInput) -> Result<(), ProviderFailure> {
        {
            let mut records = self.records.lock().unwrap();
            records.attachment_counts.push(input.attachments.len());
            records
                .modes
                .push(input.mode.as_ref().map(|mode| mode.as_str().to_owned()));
            records.skills.push(input.skills);
            records
                .histories
                .entry(self.history.clone())
                .or_default()
                .push(*blake3::hash(input.text.as_bytes()).as_bytes());
            if let Some((workspace, page)) = records.page.clone() {
                let observed = records
                    .files
                    .get(&self.folder)
                    .or_else(|| records.private_history.get(&self.history))
                    .cloned();
                records.observed.push(observed);
                // A fake tool result is kept only by the agent. It is
                // deliberately never put in its public answer.
                if input
                    .text
                    .contains("This task may work in the current profile")
                {
                    assert!(!workspace.is_nil());
                    records.files.insert(self.folder.clone(), page.clone());
                    records.private_history.insert(self.history.clone(), page);
                }
            }
            records.inputs.push(input.text);
        }
        self.events.push_back(AgentEvent::TurnStarted {
            turn_id: input.turn_id,
        });
        if self.plan.cancelled {
            self.events.push_back(AgentEvent::TurnCancelled {
                turn_id: input.turn_id,
                reason: koru_session_protocol::CancelReason::Run,
            });
        } else if let Some(secret) = self.plan.question {
            let request_id = koru_session_protocol::QuestionRequestId::mint();
            let questions = vec![koru_session_protocol::AgentQuestion {
                id: "q".into(),
                header: String::new(),
                question: "Synthetic question".into(),
                options: vec![],
                allow_other: true,
                secret,
            }];
            self.question = Some((request_id, input.turn_id, questions.clone()));
            self.events.push_back(AgentEvent::QuestionsRequired {
                turn_id: input.turn_id,
                request_id,
                questions,
                blocking: true,
                delivery: koru_session_protocol::QuestionsDelivery::InTurn,
            });
        } else if self.plan.spend || (!self.plan.lost && !self.plan.hold) {
            if self.plan.spend {
                let tool_call_id: koru_session_protocol::ToolCallId =
                    uuid::Uuid::new_v4().to_string().parse().unwrap();
                self.events.push_back(AgentEvent::ToolStarted {
                    turn_id: input.turn_id,
                    tool_call_id: tool_call_id.clone(),
                    label: "Read the sheet".into(),
                    input: None,
                    parent: None,
                });
                self.events.push_back(AgentEvent::ToolCompleted {
                    turn_id: input.turn_id,
                    tool_call_id,
                    succeeded: true,
                    tool: Some(koru_session_protocol::ToolKind::McpTool),
                    failure: None,
                    detail: None,
                    output: None,
                });
                self.events.push_back(AgentEvent::Usage {
                    turn_id: input.turn_id,
                    usage: koru_session_protocol::AgentUsage {
                        input_tokens: Some(1200),
                        output_tokens: Some(340),
                        cached_input_tokens: Some(9000),
                        cache_write_tokens: Some(500),
                        ..Default::default()
                    },
                });
            }
            if self.plan.lost || self.plan.hold {
                self.events.push_back(AgentEvent::Usage {
                    turn_id: input.turn_id,
                    usage: koru_session_protocol::AgentUsage {
                        input_tokens: Some(25_000),
                        ..Default::default()
                    },
                });
                return Ok(());
            }
            self.events.push_back(AgentEvent::MessageDelta {
                turn_id: input.turn_id,
                text: "synthetic reply".into(),
            });
            self.events.push_back(AgentEvent::TurnCompleted {
                turn_id: input.turn_id,
            });
        }
        Ok(())
    }
    fn steer(&mut self, input: AgentInput) -> Result<(), ProviderFailure> {
        let mut records = self.records.lock().unwrap();
        records.steers.push(input.text.clone());
        match self.plan.steering {
            Some(Steering::Accepted | Steering::Lost) => {
                records
                    .histories
                    .entry(self.history.clone())
                    .or_default()
                    .push(*blake3::hash(input.text.as_bytes()).as_bytes());
                if matches!(self.plan.steering, Some(Steering::Lost)) {
                    Err(failure())
                } else {
                    Ok(())
                }
            }
            _ => Err(ProviderFailure::new(
                koru_session_protocol::ErrorCode::InvalidTransition,
                ProviderStage::Submit,
                ProviderDiagnostic::InvalidState,
            )),
        }
    }
    fn next_event(&mut self, _: Duration) -> Result<Option<AgentEvent>, ProviderFailure> {
        if self.plan.lost && self.events.is_empty() {
            return Err(failure());
        }
        if self.plan.hold && self.events.is_empty() {
            std::thread::yield_now();
        }
        let event = self.events.pop_front();
        self.last_tool_bytes = match &event {
            Some(AgentEvent::ToolStarted { .. }) => Some(42),
            Some(AgentEvent::ToolCompleted { .. }) => Some(31_000),
            _ => None,
        };
        Ok(event)
    }
    fn last_tool_text_bytes(&self) -> Option<u64> {
        self.last_tool_bytes
    }
    fn cancel(&mut self, _: AgentTurnId) -> Result<(), ProviderFailure> {
        Ok(())
    }
    fn answer_approval(
        &mut self,
        _: ApprovalId,
        _: ApprovalDecision,
        _: Option<ApprovalChoiceId>,
    ) -> Result<(), ProviderFailure> {
        Ok(())
    }
    fn answer_questions(
        &mut self,
        request: koru_session_protocol::QuestionRequestId,
        answers: Option<Vec<koru_session_protocol::QuestionAnswer>>,
    ) -> Result<(), ProviderFailure> {
        let (expected, turn_id, questions) = self.question.take().ok_or_else(failure)?;
        if request != expected {
            return Err(failure());
        }
        let answers = answers.unwrap_or_default();
        self.records.lock().unwrap().answers.push(answers.clone());
        self.events.push_back(AgentEvent::QuestionsResolved {
            turn_id,
            request_id: request,
            outcome: koru_session_protocol::QuestionsOutcome::Answered {
                answers: koru_session_protocol::withhold_secrets(&questions, &answers),
            },
        });
        self.events.push_back(AgentEvent::MessageDelta {
            turn_id,
            text: "finished".into(),
        });
        self.events.push_back(AgentEvent::TurnCompleted { turn_id });
        Ok(())
    }
    fn diagnostics(&self) -> ProviderDiagnostics {
        Default::default()
    }
    fn resume_token(&self) -> Option<ProviderResumeToken> {
        (!self.plan.no_resume).then(|| self.history.parse().unwrap())
    }
    fn replayed_input_hashes(&self) -> &[[u8; 32]] {
        &self.hashes
    }
    fn shutdown(&mut self) -> Result<(), ProviderFailure> {
        self.records.lock().unwrap().stopped += 1;
        if self.plan.fail_retirement {
            Err(failure())
        } else if self.plan.ended_by_force {
            Err(ProviderFailure::new(
                koru_session_protocol::ErrorCode::ProviderFailed,
                ProviderStage::Shutdown,
                ProviderDiagnostic::Timeout,
            ))
        } else {
            Ok(())
        }
    }
}

struct TestPort {
    profile: Mutex<Option<crate::membership::ProfileWorkspaces>>,
    task: Mutex<Option<crate::reach::Task>>,
    instructions: Mutex<koru_delegate_preamble::Resolved>,
    assigned: Mutex<Option<koru_delegate_preamble::Resolved>>,
    db: Mutex<Database>,
    bot: Uuid,
    worker: Uuid,
    context: Mutex<Option<String>>,
    offers: Mutex<Vec<Delivery>>,
    events: Mutex<Vec<AgentEvent>>,
    issued: Mutex<std::collections::BTreeMap<Uuid, Uuid>>,
    fail_publish: AtomicBool,
    final_stats: Mutex<Option<crate::messages::RunStats>>,
    steering_message: Mutex<Option<Envelope>>,
    question_answers: Mutex<crate::questions::Transient>,
}
impl Port for TestPort {
    fn instructions(&self) -> koru_delegate_preamble::Resolved {
        self.instructions.lock().unwrap().clone()
    }
    fn assigned_instructions(&self) -> Option<koru_delegate_preamble::Resolved> {
        self.assigned.lock().unwrap().clone()
    }
    fn input(&self, delivery: &Delivery) -> Result<crate::workspace::input::Prepared, Error> {
        use crate::workspace::input::{File, Prepared};
        let mut files = vec![];
        for message in delivery.context.iter().chain(&delivery.work) {
            for value in &message.content.attachments {
                let a: koru_ai_core::ChatAttachment =
                    serde_json::from_value(value.clone()).unwrap();
                let path = a.reference_path.unwrap_or_else(|| {
                    if cfg!(windows) {
                        r"C:\fixture\image.png"
                    } else {
                        "/fixture/image.png"
                    }
                    .into()
                });
                files.push(File {
                    id: a.id.as_uuid(),
                    kind: a.kind,
                    image: (a.kind == koru_ai_core::AttachmentKind::Image).then(|| {
                        crate::workspace::input::Image {
                            path: path.clone(),
                            media_type: "image/png".into(),
                        }
                    }),
                    path,
                });
            }
        }
        Ok(Prepared {
            delivery_hash: crate::workspace::input::digest(delivery)?,
            files,
        })
    }
    fn limited_directory(&self, workspace: Uuid) -> Result<std::path::PathBuf, Error> {
        Ok(crate::folders::limited_path(
            &directed::root(),
            self.bot,
            workspace,
        ))
    }
    fn context(&self, thread: Uuid) -> Result<Context, Error> {
        let text = self
            .context
            .lock()
            .unwrap()
            .clone()
            .ok_or(Error::NotAllowed)?;
        if let Some(proof) = self.profile.lock().unwrap().as_ref() {
            let mut db = self.db.lock().unwrap();
            let sources = db.launch_sources(
                crate::authority::Worker {
                    bot: self.bot,
                    incarnation: self.worker,
                },
                thread,
                9,
                Some(proof),
            )?;
            *self.task.lock().unwrap() = match sources.launch {
                Some(crate::reach::Launch::Start { task, .. }) => task,
                _ => None,
            };
            return Ok(Context {
                launch: sources.launch,
                limit: None,
                role: Some(Page { id: self.bot, text }),
                knowledge: vec![],
                memory: sources.memory.map(|id| Page {
                    id,
                    text: "private-home-memory".into(),
                }),
            });
        }
        Ok(Context {
            launch: None,
            limit: None,
            role: Some(Page { id: self.bot, text }),
            knowledge: vec![],
            memory: None,
        })
    }
    fn credential(&self, thread: Uuid, _: Uuid) -> Result<SessionGrant, Error> {
        let session = SessionId::mint();
        let db = self.db.lock().unwrap();
        db.connection.execute("INSERT OR IGNORE INTO workers(bot,incarnation,started_at_ms,last_heard_at_ms) VALUES (?1,?2,1,1)",rusqlite::params![self.bot.to_string(),self.worker.to_string()])?;
        db.connection.execute("INSERT INTO credentials(digest,scope,bot,thread,session,worker_incarnation,grant) VALUES (?1,'owner',?2,?3,?4,?5,x'7b7d')",rusqlite::params![blake3::hash(session.to_string().as_bytes()).as_bytes().as_slice(),self.bot.to_string(),thread.to_string(),session.to_string(),self.worker.to_string()])?;
        drop(db);
        self.issued
            .lock()
            .unwrap()
            .insert(thread, session.as_uuid());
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
        budget: usize,
    ) -> Result<Option<Delivery>, Error> {
        assert_eq!(
            self.issued.lock().unwrap().get(&thread),
            Some(&session),
            "claim must use the engine-issued incarnation"
        );
        let proof = self.profile.lock().unwrap().clone();
        let expected = *self.task.lock().unwrap();
        let delivery = self.db.lock().unwrap().claim_with_provenance(
            self.bot,
            thread,
            self.worker,
            session,
            resume,
            budget,
            10,
            None,
            crate::reach::Access {
                proof: proof.as_ref(),
                expected,
            },
        )?;
        if let Some(delivery) = &delivery {
            self.offers.lock().unwrap().push(delivery.clone());
        }
        Ok(delivery)
    }
    fn accepted(&self, turn: Turn, delivery: Uuid) -> Result<(), Error> {
        self.db.lock().unwrap().delivery_accepted(turn, delivery)
    }
    fn unknown(&self, turn: Turn, delivery: Uuid) -> Result<(), Error> {
        self.db
            .lock()
            .unwrap()
            .mark_delivery_unknown(turn, delivery)
    }
    fn event(&self, turn: Turn, event: &AgentEvent) -> Result<(), Error> {
        if matches!(
            event,
            AgentEvent::QuestionsRequired { .. } | AgentEvent::QuestionsResolved { .. }
        ) {
            let mut db = self.db.lock().unwrap();
            db.question_event(turn, event, 10)?;
            if let AgentEvent::QuestionsRequired { request_id, .. } = event {
                db.answer_question(
                    &Person {
                        owner: "owner".into(),
                        sender: "person".into(),
                    },
                    Uuid::new_v4(),
                    request_id.as_uuid(),
                    &crate::questions::Answer::Questions {
                        answers: Some(vec![koru_session_protocol::QuestionAnswer {
                            question_id: "q".into(),
                            value: koru_session_protocol::QuestionAnswerValue::Text {
                                text: "synthetic answer".into(),
                            },
                        }]),
                    },
                    &mut self.question_answers.lock().unwrap(),
                    10,
                )?;
            }
        }
        if matches!(event, AgentEvent::MessageDelta { .. })
            && let Some(message) = self.steering_message.lock().unwrap().take()
        {
            self.db.lock().unwrap().accept_message(
                &Person {
                    owner: "owner".into(),
                    sender: "person".into(),
                },
                &message,
                10,
            )?;
        }
        self.events.lock().unwrap().push(event.clone());
        Ok(())
    }
    fn answers(&self, turn: Turn) -> Result<Vec<crate::questions::Delivery>, Error> {
        self.db
            .lock()
            .unwrap()
            .pending_question_answers(turn, &self.question_answers.lock().unwrap())
    }
    fn answer_sent(&self, turn: Turn, question: Uuid, command: Uuid) -> Result<(), Error> {
        self.db
            .lock()
            .unwrap()
            .question_answer_sent(turn, question, command)
    }
    fn offer_steer(&self, turn: Turn, budget: usize) -> Result<Option<Delivery>, Error> {
        self.db.lock().unwrap().offer_steer(turn, budget, 10)
    }
    fn reject_steer(&self, turn: Turn, delivery: Uuid) -> Result<(), Error> {
        self.db.lock().unwrap().reject_steer(turn, delivery)
    }
    fn publish(
        &self,
        turn: Turn,
        command: Uuid,
        body: String,
        stats: crate::messages::RunStats,
    ) -> Result<(), Error> {
        if self.fail_publish.load(std::sync::atomic::Ordering::Acquire) {
            return Err(Error::StorageUnavailable);
        }
        self.db.lock().unwrap().publish_reply(
            &crate::messages::Publish {
                command,
                turn,
                body,
                outputs: vec![],
                stats: Some(stats),
            },
            11,
        )?;
        Ok(())
    }
    fn retired(&self, turn: Turn, stats: Option<crate::messages::RunStats>) -> Result<(), Error> {
        *self.final_stats.lock().unwrap() = stats;
        self.db.lock().unwrap().interrupt_turn(turn)
    }
}
struct Fixture {
    port: Arc<TestPort>,
    records: Arc<Mutex<Records>>,
    database: Arc<Mutex<BotDatabase>>,
    thread: Uuid,
}
impl Fixture {
    fn new() -> Self {
        Self::with_message("owed synthetic work".into(), vec![])
    }
    fn with_message(body: String, references: Vec<serde_json::Value>) -> Self {
        let db = Database::in_memory().unwrap();
        let bot = Uuid::new_v4();
        let thread = Uuid::new_v4();
        db.connection.execute("INSERT INTO bots(id,owner,name,settings,access,knowledge_pages,visibility) VALUES (?1,'owner','fixture',x'7b7d',x'7b7d',x'5b5d','private')",[bot.to_string()]).unwrap();
        db.connection.execute("INSERT INTO threads(id,bot,kind,title,lifecycle) VALUES (?1,?2,'main','','active')",rusqlite::params![thread.to_string(),bot.to_string()]).unwrap();
        db.connection.execute("INSERT INTO participants(thread,participant,kind) VALUES (?1,'person','person'),(?1,?2,'bot')",rusqlite::params![thread.to_string(),bot.to_string()]).unwrap();
        let f = Self {
            port: Arc::new(TestPort {
                profile: Mutex::new(None),
                task: Mutex::new(None),
                instructions: Mutex::new(koru_delegate_preamble::session::bundled()),
                assigned: Mutex::new(None),
                db: Mutex::new(db),
                bot,
                worker: Uuid::new_v4(),
                context: Mutex::new(Some("current role".into())),
                offers: Mutex::new(vec![]),
                events: Mutex::new(vec![]),
                issued: Mutex::new(Default::default()),
                fail_publish: AtomicBool::new(false),
                final_stats: Mutex::default(),
                steering_message: Mutex::new(None),
                question_answers: Mutex::new(Default::default()),
            }),
            records: Arc::new(Mutex::new(Records::default())),
            database: Arc::new(Mutex::new(BotDatabase::in_memory().unwrap())),
            thread,
        };
        f.port
            .db
            .lock()
            .unwrap()
            .accept_message(
                &Person {
                    owner: "owner".into(),
                    sender: "person".into(),
                },
                &Envelope {
                    mentions: Vec::new(),
                    id: Uuid::new_v4(),
                    to: bot,
                    thread: Some(thread),
                    in_reply_to: None,
                    body,
                    attachments: vec![],
                    references,
                    deadline_ms: None,
                    reply_to: ReplyTo::Thread,
                },
                1,
            )
            .unwrap();
        f
    }
    fn start(&self) -> Start {
        Start {
            fresh: false,
            fresh_before_ms: None,
            thread: self.thread,
            worker: self.port.worker,
            request: ManagedProviderRequest {
                provider: "scripted".parse().unwrap(),
                executable: "never-launched".into(),
                working_directory: std::env::current_dir().unwrap(),
                delegation: None,
                selection: None,
                mcp_servers: vec![],
                questions: false,
                account: None,
            },
            factory: Arc::new(Factory(self.records.clone())),
            port: self.port.clone(),
        }
    }
    fn run(&self) -> Result<(), Failure> {
        let (_, commands) = mpsc::sync_channel(1);
        run::run(
            self.start(),
            self.database.clone(),
            Arc::new(AtomicBool::new(false)),
            commands,
        )
    }
    fn plan(&self, plan: Plan) {
        self.records.lock().unwrap().plans.push_back(plan);
    }
    fn input(&self, index: usize) -> serde_json::Value {
        serde_json::from_str(&self.records.lock().unwrap().inputs[index]).unwrap()
    }
}

#[test]
fn selected_skills_reach_the_provider_once_in_first_seen_order() {
    let f = Fixture::new();
    for names in [vec!["review-doc", "build"], vec!["build", "test"]] {
        f.port
            .db
            .lock()
            .unwrap()
            .accept_message(
                &Person {
                    owner: "owner".into(),
                    sender: "person".into(),
                },
                &Envelope {
                    mentions: Vec::new(),
                    id: Uuid::new_v4(),
                    to: f.port.bot,
                    thread: Some(f.thread),
                    in_reply_to: None,
                    body: "Use the selected skills".into(),
                    attachments: vec![],
                    references: names
                        .into_iter()
                        .map(|name| serde_json::json!({"kind":"skill","name":name}))
                        .collect(),
                    deadline_ms: None,
                    reply_to: Default::default(),
                },
                1,
            )
            .unwrap();
    }
    f.run().unwrap();
    assert_eq!(
        f.records.lock().unwrap().skills,
        vec![vec!["review-doc", "build", "test"]]
    );
    assert!(
        f.input(0)["delivery"]["work"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["content"]["references"][0]["name"] == "review-doc")
    );
}

#[test]
fn provider_capability_selects_native_image_or_explicit_path_input() {
    for native_images in [false, true] {
        let f = Fixture::new();
        let mut record = crate::attachments::tests::record(f.thread, 5);
        record.attachment.kind = koru_ai_core::AttachmentKind::Image;
        record.attachment.source = koru_ai_core::AttachmentSource::Drop;
        record.attachment.reference_path = None;
        record.attachment.byte_count = 10;
        record.attachment.media_type = "image/png".into();
        let person = Person {
            owner: "owner".into(),
            sender: "person".into(),
        };
        {
            let mut db = f.port.db.lock().unwrap();
            db.stage_attachment(&person, &record).unwrap();
            db.accept_message(
                &person,
                &Envelope {
                    mentions: Vec::new(),
                    id: Uuid::new_v4(),
                    to: f.port.bot,
                    thread: Some(f.thread),
                    body: "image".into(),
                    in_reply_to: None,
                    attachments: vec![serde_json::json!(record.attachment.id.as_uuid())],
                    references: vec![],
                    deadline_ms: None,
                    reply_to: ReplyTo::Thread,
                },
                1,
            )
            .unwrap();
        }
        f.plan(Plan {
            native_images,
            ..Default::default()
        });
        f.run().unwrap();
        assert_eq!(
            f.records.lock().unwrap().attachment_counts,
            vec![usize::from(native_images)]
        );
        assert_eq!(f.input(0)["native_images"], native_images);
        assert!(
            f.input(0)["files"][0]["path"]
                .as_str()
                .unwrap()
                .ends_with("image.png")
        );
    }
}

#[test]
fn file_paths_are_part_of_the_exact_journaled_input_and_resume_proof() {
    let f = Fixture::new();
    let mut record = crate::attachments::tests::record(f.thread, 6);
    record.attachment.reference_path = Some(
        if cfg!(windows) {
            r"C:\fixture\source.txt"
        } else {
            "/fixture/source.txt"
        }
        .into(),
    );
    let person = Person {
        owner: "owner".into(),
        sender: "person".into(),
    };
    {
        let mut db = f.port.db.lock().unwrap();
        db.stage_attachment(&person, &record).unwrap();
        db.accept_message(
            &person,
            &Envelope {
                mentions: Vec::new(),
                id: Uuid::new_v4(),
                to: f.port.bot,
                thread: Some(f.thread),
                body: "read this".into(),
                in_reply_to: None,
                attachments: vec![serde_json::json!(record.attachment.id.as_uuid())],
                references: vec![],
                deadline_ms: None,
                reply_to: ReplyTo::Thread,
            },
            1,
        )
        .unwrap();
    }
    f.plan(Plan {
        lost: true,
        ..Default::default()
    });
    assert!(f.run().is_err());
    let first = f.input(0);
    assert_eq!(
        first["files"][0]["path"],
        record.attachment.reference_path.unwrap()
    );
    assert_eq!(first["native_images"], false);
    f.run().unwrap();
    let resumed = f.input(1);
    assert!(resumed["delivery"]["work"].as_array().unwrap().is_empty());
    assert!(
        !resumed["delivery"]["resume_accepted"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn provider_questions_deliver_once_and_finish_without_journaling_secret_text() {
    for secret in [false, true] {
        let f = Fixture::new();
        f.plan(Plan {
            question: Some(secret),
            ..Default::default()
        });
        let mut pool = Pool::new(f.port.worker, BotDatabase::in_memory().unwrap()).unwrap();
        pool.admit(f.start()).unwrap();
        let done = finish(&mut pool);
        assert!(done.result.is_ok(), "{:?}", done.result);
        assert_eq!(f.records.lock().unwrap().answers.len(), 1);
        assert!(
            f.port
                .db
                .lock()
                .unwrap()
                .read_questions(
                    &Person {
                        owner: "owner".into(),
                        sender: "person".into()
                    },
                    f.thread
                )
                .unwrap()
                .is_empty()
        );
        if secret {
            assert!(
                !serde_json::to_string(&*f.port.events.lock().unwrap())
                    .unwrap()
                    .contains("synthetic answer")
            );
            let payloads = f
                .port
                .db
                .lock()
                .unwrap()
                .connection
                .prepare("SELECT payload FROM messages")
                .unwrap()
                .query_map([], |r| r.get::<_, Vec<u8>>(0))
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            assert!(
                payloads
                    .iter()
                    .all(|v| !String::from_utf8_lossy(v).contains("synthetic answer"))
            );
        }
    }
}

#[test]
fn an_unqualified_route_leaves_input_for_the_next_turn() {
    unqualified_input(false);
}

#[test]
fn claude_076_queues_input_after_the_collaboration_completion_failure() {
    unqualified_input(true);
}

fn unqualified_input(unqualified_claude: bool) {
    let f = Fixture::new();
    f.plan(Plan {
        unqualified_claude,
        ..Default::default()
    });
    *f.port.steering_message.lock().unwrap() = Some(Envelope {
        mentions: Vec::new(),
        id: Uuid::new_v4(),
        to: f.port.bot,
        thread: Some(f.thread),
        in_reply_to: None,
        body: "wait for next turn".into(),
        attachments: vec![],
        references: vec![],
        deadline_ms: None,
        reply_to: ReplyTo::Thread,
    });
    f.run().unwrap();
    assert!(f.records.lock().unwrap().steers.is_empty());
    f.run().unwrap();
    assert_eq!(
        f.input(1)["delivery"]["work"][0]["content"]["body"],
        "wait for next turn"
    );
}

#[test]
fn native_steer_confirmation_and_lost_confirmation_preserve_delivery_evidence() {
    for outcome in [Steering::Accepted, Steering::Rejected, Steering::Lost] {
        let f = Fixture::new();
        f.plan(Plan {
            steering: Some(outcome),
            ..Default::default()
        });
        *f.port.steering_message.lock().unwrap() = Some(Envelope {
            mentions: Vec::new(),
            id: Uuid::new_v4(),
            to: f.port.bot,
            thread: Some(f.thread),
            in_reply_to: None,
            body: "new steering request".into(),
            attachments: vec![],
            references: vec![],
            deadline_ms: None,
            reply_to: ReplyTo::Thread,
        });
        let result = f.run();
        assert_eq!(result.is_err(), matches!(outcome, Steering::Lost));
        assert_eq!(f.records.lock().unwrap().steers.len(), 1);
        let owed: u64 = f
            .port
            .db
            .lock()
            .unwrap()
            .connection
            .query_row(
                "SELECT count(*) FROM obligations WHERE state IN ('owed','delivered')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        match outcome {
            Steering::Accepted => assert_eq!(owed, 0),
            Steering::Rejected => {
                assert_eq!(owed, 1);
                f.run().unwrap();
                assert_eq!(
                    f.input(1)["delivery"]["work"][0]["content"]["body"],
                    "new steering request"
                );
            }
            Steering::Lost => {
                assert_eq!(owed, 2);
                f.run().unwrap();
                let input = f.input(1);
                assert!(input["delivery"]["work"].as_array().unwrap().is_empty());
                assert_eq!(
                    input["delivery"]["resume_accepted"]
                        .as_array()
                        .unwrap()
                        .len(),
                    2
                );
            }
        }
    }
}

#[test]
fn unexpected_provider_cancellation_preserves_owed_work_and_confirms_shutdown() {
    let f = Fixture::new();
    f.plan(Plan {
        cancelled: true,
        ..Default::default()
    });
    assert!(matches!(f.run(), Err(Failure::ProviderEnded)));
    assert_eq!(f.records.lock().unwrap().stopped, 1);
    assert_eq!(
        f.port
            .db
            .lock()
            .unwrap()
            .connection
            .query_row(
                "SELECT count(*) FROM obligations WHERE state IN ('owed','delivered')",
                [],
                |r| r.get::<_, u64>(0)
            )
            .unwrap(),
        1
    );
    assert_eq!(
        f.port
            .db
            .lock()
            .unwrap()
            .connection
            .query_row(
                "SELECT count(*) FROM messages WHERE sender=?1",
                [f.port.bot.to_string()],
                |r| r.get::<_, u64>(0)
            )
            .unwrap(),
        0
    );
}

#[test]
fn lost_acceptance_is_reconciled_from_exact_replay_without_resending_work() {
    let f = Fixture::new();
    f.plan(Plan {
        lost: true,
        ..Default::default()
    });
    assert!(f.run().is_err());
    let first = f.port.offers.lock().unwrap()[0].id;
    f.run().unwrap();
    let input = f.input(1);
    assert!(input["delivery"]["work"].as_array().unwrap().is_empty());
    assert_eq!(input["delivery"]["resume_accepted"][0], first.to_string());
    assert_eq!(input["context"], serde_json::Value::Null);
    assert_eq!(f.records.lock().unwrap().starts, vec![false, true]);
    // Completion publishes before retirement; the obligation is answered.
    assert_eq!(
        f.port
            .db
            .lock()
            .unwrap()
            .connection
            .query_row(
                "SELECT count(*) FROM obligations WHERE state='answered'",
                [],
                |r| r.get::<_, u64>(0)
            )
            .unwrap(),
        1
    );
    assert_eq!(
        f.port
            .events
            .lock()
            .unwrap()
            .iter()
            .filter(|e| matches!(e, AgentEvent::MessageDelta { .. }))
            .count(),
        1
    );
    f.run().unwrap();
    assert_eq!(
        f.records.lock().unwrap().inputs.len(),
        2,
        "answered work must not be claimed again"
    );
}

#[test]
fn missing_input_replay_resends_current_context_as_well_as_owed_work() {
    let f = Fixture::new();
    f.plan(Plan {
        lost: true,
        ..Default::default()
    });
    assert!(f.run().is_err());
    // The journal was saved, but the provider never retained this input.
    f.records.lock().unwrap().inputs.clear();
    f.records.lock().unwrap().histories.clear();
    f.run().unwrap();
    assert_eq!(f.input(0)["context"]["role"]["text"], "current role");
    assert_eq!(f.input(0)["delivery"]["work"].as_array().unwrap().len(), 1);
    assert!(f.input(0)["delivery"]["uncertain"].as_bool().unwrap());
}

#[test]
fn two_conversations_have_independent_sessions_and_retirement() {
    let f = Fixture::new();
    let thread = Uuid::new_v4();
    {
        let mut db = f.port.db.lock().unwrap();
        db.connection.execute("INSERT INTO threads(id,bot,kind,title,lifecycle) VALUES (?1,?2,'conversation','','active')",rusqlite::params![thread.to_string(),f.port.bot.to_string()]).unwrap();
        db.connection.execute("INSERT INTO participants(thread,participant,kind) VALUES (?1,'person','person'),(?1,?2,'bot')",rusqlite::params![thread.to_string(),f.port.bot.to_string()]).unwrap();
        db.accept_message(
            &Person {
                owner: "owner".into(),
                sender: "person".into(),
            },
            &Envelope {
                mentions: Vec::new(),
                id: Uuid::new_v4(),
                to: f.port.bot,
                thread: Some(thread),
                in_reply_to: None,
                body: "second thread".into(),
                attachments: vec![],
                references: vec![],
                deadline_ms: None,
                reply_to: ReplyTo::Thread,
            },
            1,
        )
        .unwrap();
    }
    f.plan(Plan {
        hold: true,
        ..Default::default()
    });
    let mut pool = Pool::new(f.port.worker, BotDatabase::in_memory().unwrap()).unwrap();
    pool.admit(f.start()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while f.records.lock().unwrap().inputs.is_empty() {
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    let mut second = f.start();
    second.thread = thread;
    pool.admit(second).unwrap();
    assert_eq!(pool.occupied(), 2);
    let done = finish(&mut pool);
    assert_eq!(done.thread, thread);
    assert!(done.retired);
    assert_eq!(pool.occupied(), 1);
    let db = f.port.db.lock().unwrap();
    let running: u64 = db
        .connection
        .query_row(
            "SELECT count(*) FROM turns WHERE thread=?1 AND state='running'",
            [f.thread.to_string()],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(running, 1);
    drop(db);
    pool.stop(f.thread);
    assert!(finish(&mut pool).retired);
    assert_eq!(pool.occupied(), 0);
}

#[test]
fn failed_resume_retires_first_and_rebuilds_with_new_credentials_and_current_pages() {
    let f = Fixture::new();
    f.plan(Plan {
        lost: true,
        ..Default::default()
    });
    assert!(f.run().is_err());
    *f.port.context.lock().unwrap() = Some("changed role".into());
    f.plan(Plan {
        fail_resume: true,
        ..Default::default()
    });
    f.plan(Plan::default());
    f.run().unwrap();
    assert_eq!(f.records.lock().unwrap().starts, vec![false, true, false]);
    assert_eq!(f.records.lock().unwrap().stopped, 3);
    let records = f.records.lock().unwrap();
    assert_eq!(
        records
            .credentials
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        3
    );
    drop(records);
    assert_eq!(f.input(1)["context"]["role"]["text"], "changed role");
    assert_eq!(f.input(1)["delivery"]["work"].as_array().unwrap().len(), 1);
    assert!(f.input(1)["delivery"]["continuation"].as_bool().unwrap());
}

#[test]
fn unqualified_provider_rebuilds_and_unreadable_context_never_launches() {
    let f = Fixture::new();
    f.plan(Plan {
        no_resume: true,
        lost: true,
        ..Default::default()
    });
    assert!(f.run().is_err());
    f.run().unwrap();
    assert_eq!(f.records.lock().unwrap().starts, vec![false, false]);
    assert_eq!(f.input(1)["delivery"]["work"].as_array().unwrap().len(), 1);
    *f.port.context.lock().unwrap() = None;
    assert!(matches!(f.run(), Err(Failure::Engine(Error::NotAllowed))));
    assert_eq!(f.records.lock().unwrap().starts.len(), 2);
}

#[test]
fn current_context_and_delivery_share_one_input_budget() {
    let f = Fixture::new();
    *f.port.context.lock().unwrap() = Some("r".repeat(MAX_INPUT_BYTES - 8192));
    f.run().unwrap();
    assert!(f.records.lock().unwrap().inputs[0].len() <= MAX_INPUT_BYTES);
    let f = Fixture::new();
    *f.port.context.lock().unwrap() = Some("r".repeat(MAX_INPUT_BYTES));
    assert!(matches!(
        f.run(),
        Err(Failure::Engine(Error::InputTooSmall))
    ));
    assert!(f.port.offers.lock().unwrap().is_empty());
}

fn finish(pool: &mut Pool) -> Finished {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(done) = pool.finished().pop() {
            return done;
        }
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
}

#[test]
fn pending_and_running_sessions_keep_worker_awake_and_duplicate_pair_is_refused() {
    let f = Fixture::new();
    f.plan(Plan {
        hold: true,
        ..Default::default()
    });
    let mut pool = Pool::new(f.port.worker, BotDatabase::in_memory().unwrap()).unwrap();
    pool.admit(f.start()).unwrap();
    assert_eq!(pool.occupied(), 1);
    assert_eq!(pool.admit(f.start()), Err(Error::Conflict));
    pool.stop(f.thread);
    assert!(finish(&mut pool).retired);
    assert_eq!(pool.occupied(), 0);
}

/// **An agent ended by force is retired** (2026-11-25: "not able to start
/// scout again"). Claude's agent outlives its shutdown wait, is
/// terminated, and the failure says so: the resume that failed rebuilds,
/// and a finished conversation frees its slot for the next start.
#[test]
fn an_agent_ended_by_force_is_retired_and_its_failed_resume_rebuilds() {
    let f = Fixture::new();
    f.run().unwrap();
    f.plan(Plan {
        fail_resume: true,
        ended_by_force: true,
        ..Default::default()
    });
    f.plan(Plan {
        ended_by_force: true,
        ..Default::default()
    });
    f.run().unwrap();
    assert_eq!(f.records.lock().unwrap().starts, vec![false, true, false]);
    let f = Fixture::new();
    f.plan(Plan {
        ended_by_force: true,
        ..Default::default()
    });
    let mut pool = Pool::new(f.port.worker, BotDatabase::in_memory().unwrap()).unwrap();
    pool.admit(f.start()).unwrap();
    assert!(finish(&mut pool).retired);
    assert_eq!(pool.occupied(), 0);
    pool.admit(f.start()).unwrap();
}

#[test]
fn unconfirmed_probe_cleanup_keeps_capacity_before_control_exists() {
    let f = Fixture::new();
    f.plan(Plan {
        probe_cleanup_failed: true,
        ..Default::default()
    });
    let mut pool = Pool::new(f.port.worker, BotDatabase::in_memory().unwrap()).unwrap();
    pool.admit(f.start()).unwrap();
    let result = finish(&mut pool);
    assert!(matches!(result.result, Err(Failure::RetirementUnconfirmed)));
    assert!(!result.retired);
    assert!(f.records.lock().unwrap().starts.is_empty());
    assert_eq!(pool.occupied(), 1);
    assert_eq!(pool.admit(f.start()), Err(Error::Conflict));
}

#[test]
fn unconfirmed_shutdown_keeps_slot_fenced_and_never_launches_rebuild() {
    let f = Fixture::new();
    f.run().unwrap();
    f.plan(Plan {
        fail_resume: true,
        fail_retirement: true,
        ..Default::default()
    });
    assert!(matches!(f.run(), Err(Failure::RetirementUnconfirmed)));
    assert_eq!(f.records.lock().unwrap().starts, vec![false, true]);
    let f = Fixture::new();
    f.plan(Plan {
        fail_retirement: true,
        ..Default::default()
    });
    let mut pool = Pool::new(f.port.worker, BotDatabase::in_memory().unwrap()).unwrap();
    pool.admit(f.start()).unwrap();
    assert!(!finish(&mut pool).retired);
    assert_eq!(pool.occupied(), 1);
    assert!(pool.finished().is_empty());
    assert_eq!(pool.admit(f.start()), Err(Error::Conflict));
}

#[test]
fn final_usage_survives_stop_or_provider_exit_and_supersedes_the_previous_report() {
    for lost in [true, false] {
        let f = Fixture::new();
        f.plan(Plan {
            lost,
            hold: !lost,
            spend: true,
            ..Default::default()
        });
        if lost {
            assert!(matches!(f.run(), Err(Failure::ProviderEnded)));
        } else {
            let mut pool = Pool::new(f.port.worker, BotDatabase::in_memory().unwrap()).unwrap();
            pool.admit(f.start()).unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            while !f.port.events.lock().unwrap().iter().any(
                |event| matches!(event, AgentEvent::Usage { usage, .. } if usage.input_tokens == Some(25_000))
            ) {
                assert!(Instant::now() < deadline);
                std::thread::yield_now();
            }
            pool.stop(f.thread);
            assert!(finish(&mut pool).retired);
        }
        let stats = f.port.final_stats.lock().unwrap().take().unwrap();
        assert_eq!(stats.usage.unwrap().input_tokens, Some(25_000));
        assert_eq!(stats.tools.len(), 1);
    }
}

#[test]
fn failed_publish_retires_without_answering_then_two_resumes_do_not_resend_work() {
    let f = Fixture::new();
    f.plan(Plan {
        spend: true,
        ..Default::default()
    });
    f.port
        .fail_publish
        .store(true, std::sync::atomic::Ordering::Release);
    assert!(matches!(
        f.run(),
        Err(Failure::Engine(Error::StorageUnavailable))
    ));
    let original = f.port.offers.lock().unwrap()[0].id;
    let stats = f.port.final_stats.lock().unwrap().take().unwrap();
    assert_eq!(stats.usage.unwrap().input_tokens, Some(1200));
    assert_eq!(stats.tools.len(), 1);
    assert!(f.run().is_err());
    f.port
        .fail_publish
        .store(false, std::sync::atomic::Ordering::Release);
    f.run().unwrap();
    for i in [1, 2] {
        let input = f.input(i);
        assert!(input["delivery"]["work"].as_array().unwrap().is_empty());
        assert_eq!(
            input["delivery"]["resume_accepted"][0],
            original.to_string()
        );
    }
    let mut db = f.port.db.lock().unwrap();
    let replies = db.read_messages_for_bot(f.port.bot, f.thread, 0).unwrap();
    assert_eq!(
        replies
            .iter()
            .filter(|message| message.content.body == "synthetic reply")
            .count(),
        1
    );
    assert!(
        db.claim_messages(
            f.port.bot,
            f.thread,
            f.port.worker,
            Uuid::new_v4(),
            Resume::Rebuilt,
            MAX_INPUT_BYTES,
            12
        )
        .unwrap()
        .is_none()
    );
}

#[test]
fn unreadable_or_obsolete_saved_state_rebuilds_from_owed_work() {
    for state in [
        b"invalid".to_vec(),
        encode(&Saved {
            version: 2,
            token: Some("obsolete".parse().unwrap()),
            context_hash: [0; 32],
            context_delivery: None,
            inputs: vec![],
        })
        .unwrap(),
    ] {
        let f = Fixture::new();
        f.database
            .lock()
            .unwrap()
            .save(&AgentState {
                thread: f.thread,
                session: Uuid::new_v4(),
                provider: "scripted".into(),
                resume_state: state,
                last_delivery: None,
                saved_at_ms: 1,
            })
            .unwrap();
        f.run().unwrap();
        assert_eq!(f.records.lock().unwrap().starts, vec![false]);
        assert_eq!(f.input(0)["delivery"]["work"].as_array().unwrap().len(), 1);
    }
}

/// **A turn keeps what it took and spent** (Steven, 2026-11-26: "show the
/// time it took for a routine to complete and the tokens used … where the
/// tool time spend went"): the agent's usage report, every counter as it
/// gave it, and each tool call, beside its answer.
#[test]
fn a_finished_turn_keeps_its_time_usage_and_tool_calls() {
    let f = Fixture::new();
    f.plan(Plan {
        spend: true,
        ..Default::default()
    });
    f.run().unwrap();
    assert!(f.port.final_stats.lock().unwrap().is_none());
    let stats: String = f
        .port
        .db
        .lock()
        .unwrap()
        .connection
        .query_row(
            "SELECT json_extract(CAST(details AS TEXT),'$.run_stats') FROM turns WHERE state='answered'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let stats: crate::messages::RunStats = serde_json::from_str(&stats).unwrap();
    let usage = stats.usage.unwrap();
    assert_eq!(usage.input_tokens, Some(1200));
    assert_eq!(usage.output_tokens, Some(340));
    assert_eq!(usage.cached_input_tokens, Some(9000));
    assert_eq!(usage.cache_write_tokens, Some(500));
    assert_eq!(usage.reasoning_tokens, None, "not said is not zero");
    assert_eq!(stats.tools.len(), 1);
    assert_eq!(stats.tools[0].label, "Read the sheet");
    assert_eq!(stats.tools[0].kind, "mcp_tool");
    assert_eq!(stats.tools[0].request_bytes, Some(42));
    assert_eq!(stats.tools[0].result_bytes, Some(31_000));
    assert!(stats.tools[0].succeeded);
}

/// **A session from before the Bot moved is not resumed** (2026-12-01):
/// it ran in the old folder, so the conversation's next turn starts a new
/// session, rebuilt from the conversation. One saved after the move is.
#[test]
fn a_session_saved_before_the_bot_moved_is_not_resumed() {
    for (moved_at, resumed) in [(Some(5), false), (Some(1), true), (None, true)] {
        let f = Fixture::new();
        f.database
            .lock()
            .unwrap()
            .save(&AgentState {
                thread: f.thread,
                session: Uuid::new_v4(),
                provider: "scripted".into(),
                resume_state: encode(&Saved {
                    version: 1,
                    token: Some("before-the-move".parse().unwrap()),
                    context_hash: [0; 32],
                    context_delivery: None,
                    inputs: vec![],
                })
                .unwrap(),
                last_delivery: None,
                saved_at_ms: 3,
            })
            .unwrap();
        let mut start = f.start();
        start.fresh_before_ms = moved_at;
        let (_, commands) = mpsc::sync_channel(1);
        run::run(
            start,
            f.database.clone(),
            Arc::new(AtomicBool::new(false)),
            commands,
        )
        .unwrap();
        assert_eq!(
            f.records.lock().unwrap().starts,
            vec![resumed],
            "moved at {moved_at:?}"
        );
    }
}

/// **Every turn carries the conversation's approval mode** (2026-12-01):
/// Codex reads a turn with none as *Ask for approval*, so a Bot on
/// *Approve for me* asked before every command.
#[test]
fn each_turn_carries_the_conversations_approval_mode() {
    let f = Fixture::new();
    let mut start = f.start();
    start.request.selection = Some(koru_session_protocol::LaunchSelection {
        mode: Some("auto-review".parse().unwrap()),
        ..Default::default()
    });
    let (_, commands) = mpsc::sync_channel(1);
    run::run(
        start,
        f.database.clone(),
        Arc::new(AtomicBool::new(false)),
        commands,
    )
    .unwrap();
    let modes = f.records.lock().unwrap().modes.clone();
    assert!(!modes.is_empty(), "a turn ran");
    assert!(
        modes
            .iter()
            .all(|mode| mode.as_deref() == Some("auto-review")),
        "{modes:?}"
    );
}
