// SPDX-License-Identifier: MPL-2.0

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

use koru_ai_core::{
    AGENT_DEFAULT_MODEL, AiProviderId, DocumentId, ProfileId, ReasoningChoice, WorkspaceId,
    bots::{
        BOT_AVATAR_COUNT, BOT_ROLE_SCOPE, BotAccess, BotAuthority, BotCreation, BotCreationPhase,
        BotCreationReason, BotCreationStage, BotError, BotOwner, BotPage, BotRolePlacement,
        BotRoleProof, BotRoleSeed, DeviceId, UserScopeId,
    },
};
use koru_bots_engine::{
    Database, Error,
    creation::{self as c},
    folders,
    observations::LiveEvents,
    person,
    questions::Transient,
};
use koru_mcp_server::bot_service_wire::ServiceReply;
use uuid::Uuid;

use super::*;
use crate::bots_engine::{Gateway, attachments, capacity};

struct FakeAuthority {
    owner: BotOwner,
    home: WorkspaceId,
    profile: ProfileId,
    allow_workspace: AtomicBool,
    fail_role_page: AtomicBool,
    origins: Mutex<BTreeMap<DocumentId, BotRoleProof>>,
    role_writes: AtomicUsize,
}

impl FakeAuthority {
    fn new(home: WorkspaceId) -> Self {
        Self {
            owner: BotOwner {
                user_scope: UserScopeId::new(),
                device: DeviceId::from_uuid(Uuid::new_v4()),
            },
            home,
            profile: ProfileId::new(),
            allow_workspace: AtomicBool::new(true),
            fail_role_page: AtomicBool::new(false),
            origins: Mutex::new(BTreeMap::new()),
            role_writes: AtomicUsize::new(0),
        }
    }
}

impl BotAuthority for FakeAuthority {
    fn owner(&self) -> Result<BotOwner, BotError> {
        Ok(self.owner)
    }

    fn workspace(&self, workspace: WorkspaceId) -> Result<ProfileId, BotError> {
        if workspace == self.home && self.allow_workspace.load(Ordering::Relaxed) {
            Ok(self.profile)
        } else {
            Err(BotError::Forbidden)
        }
    }

    fn page(&self, page: &BotPage) -> Result<(), BotError> {
        if page.workspace == self.home && self.allow_workspace.load(Ordering::Relaxed) {
            Ok(())
        } else {
            Err(BotError::NotFound)
        }
    }

    fn create_role_page(&self, seed: &BotRoleSeed) -> Result<BotRoleProof, BotError> {
        if self.fail_role_page.load(Ordering::Relaxed) {
            return Err(BotError::Unavailable);
        }
        let mut origins = self.origins.lock().unwrap();
        let proof = origins.entry(seed.candidate).or_insert_with(|| {
            self.role_writes.fetch_add(1, Ordering::Relaxed);
            BotRoleProof {
                scope: BOT_ROLE_SCOPE.into(),
                request_key: seed.request_key.clone(),
                request_hash: seed.request_hash.clone(),
                initial_update: seed.seed.clone(),
                placement: BotRolePlacement::Live,
            }
        });
        Ok(proof.clone())
    }
}

#[derive(Default)]
struct FakeFs {
    entries: Mutex<BTreeMap<PathBuf, bool>>,
    creates: AtomicUsize,
}

impl folders::Folders for FakeFs {
    fn canonical(&self, path: &Path) -> std::io::Result<PathBuf> {
        if self.entries.lock().unwrap().contains_key(path) {
            Ok(path.to_owned())
        } else {
            Err(std::io::ErrorKind::NotFound.into())
        }
    }

    fn occupied(&self, path: &Path) -> std::io::Result<bool> {
        Ok(self.entries.lock().unwrap().contains_key(path))
    }

    fn create(&self, path: &Path) -> std::io::Result<()> {
        let mut entries = self.entries.lock().unwrap();
        if entries.insert(path.to_owned(), true).is_none() {
            self.creates.fetch_add(1, Ordering::Relaxed);
        }
        Ok(())
    }

    fn directory(&self, path: &Path) -> std::io::Result<bool> {
        Ok(self.entries.lock().unwrap().contains_key(path))
    }

    fn empty(&self, path: &Path) -> std::io::Result<bool> {
        Ok(self.entries.lock().unwrap().contains_key(path))
    }
}

struct FakeDefaults {
    agent: Mutex<Option<AiProviderId>>,
    lang: Mutex<koru_i18n::Lang>,
    resolve_calls: AtomicUsize,
}

impl FakeDefaults {
    fn with(agent: Option<&str>, lang: koru_i18n::Lang) -> Self {
        Self {
            agent: Mutex::new(agent.map(|id| AiProviderId::parse(id).unwrap())),
            lang: Mutex::new(lang),
            resolve_calls: AtomicUsize::new(0),
        }
    }
}

impl CreationDefaults for FakeDefaults {
    fn resolve_default_agent(&self) -> Result<AiProviderId, ServiceReply> {
        self.resolve_calls.fetch_add(1, Ordering::Relaxed);
        self.agent
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(no_agent_configured)
    }

    fn role_page_title(&self, _profile: ProfileId) -> String {
        let lang = *self.lang.lock().unwrap();
        koru_i18n::t(lang, koru_i18n::Key::BotsRole).to_owned()
    }
}

/// Use the real engine session with the same in-memory folder and Role
/// adapters as the Person creation fixtures.
pub(crate) fn directed_gateway(
    session: Arc<Mutex<koru_bots_engine::operations::fixture::Session>>,
    owner: UserScopeId,
    workspace: WorkspaceId,
    profile: ProfileId,
) -> Gateway {
    let mut fixture = CreationHarness::new();
    let mut authority = FakeAuthority::new(workspace);
    authority.profile = profile;
    authority.owner.user_scope = owner;
    fixture.authority = Arc::new(authority);
    let mut gateway = fixture.gateway();
    let engine = session.clone();
    gateway.creation =
        Arc::new(move |request| c::handle(&mut engine.lock().unwrap().db, request, 6));
    gateway.call = Arc::new(move |request| {
        person::handle(
            &mut session.lock().unwrap().db,
            &Default::default(),
            &mut Default::default(),
            request,
            7,
        )
    });
    gateway
}

pub(crate) fn directed_defaults() -> impl CreationDefaults {
    FakeDefaults::with(Some("agent-claude"), koru_i18n::Lang::En)
}

struct CreationHarness {
    db: Arc<Mutex<Database>>,
    authority: Arc<FakeAuthority>,
    fs: Arc<FakeFs>,
    root: PathBuf,
    home: WorkspaceId,
}

impl CreationHarness {
    fn new() -> Self {
        let home = WorkspaceId::new();
        let root = PathBuf::from(if cfg!(windows) {
            r"C:\koru-test-root"
        } else {
            "/koru-test-root"
        });
        Self {
            db: Arc::new(Mutex::new(Database::in_memory().unwrap())),
            authority: Arc::new(FakeAuthority::new(home)),
            fs: Arc::new(FakeFs {
                entries: Mutex::new(BTreeMap::from([(root.clone(), true)])),
                creates: AtomicUsize::new(0),
            }),
            root,
            home,
        }
    }

    /// Build a fresh `Gateway` against the same durable database and authority
    /// (simulating worker restart / reconstructed service state).
    fn gateway(&self) -> Gateway {
        let db_call = self.db.clone();
        let db_creation = self.db.clone();
        let events = LiveEvents::default();
        let answers = Arc::new(Mutex::new(Transient::default()));
        Gateway {
            engine_status: Arc::new(|| Err(Error::EngineUnavailable)),
            metrics_permits: Arc::new(tokio::sync::Semaphore::new(4)),
            attachments: Arc::new(|_| Err(Error::EngineUnavailable)),
            files: Arc::new(attachments::files::Native),
            capacity: capacity::Refresh::new(Arc::new(|| Ok(()))),
            authority: self.authority.clone(),
            call: Arc::new(move |request| {
                let mut db = db_call.lock().unwrap();
                let mut answers = answers.lock().unwrap();
                person::handle(&mut db, &events, &mut answers, request, 1_700_000_000_000)
            }),
            creation: Arc::new(move |request| {
                let mut db = db_creation.lock().unwrap();
                c::handle(&mut db, request, 1_700_000_000_000)
            }),
            permits: Arc::new(tokio::sync::Semaphore::new(8)),
            root: self.root.clone(),
            folders: self.fs.clone(),
        }
    }

    fn pending_count(&self) -> usize {
        let gw = self.gateway();
        let c::Reply::Pending(records) = gw
            .creation_call(self.authority.owner, c::Command::Pending { after: None })
            .unwrap()
        else {
            panic!("expected Pending reply");
        };
        records.len()
    }
}

fn decode_creation(reply: ServiceReply) -> BotCreation {
    match reply {
        ServiceReply::Ok { value } => serde_json::from_value(value).unwrap(),
        other => panic!("expected Ok creation projection, got {other:?}"),
    }
}

#[test]
fn deterministic_identity_and_face_depend_only_on_owner_and_key() {
    let owner_a = BotOwner {
        user_scope: UserScopeId::new(),
        device: DeviceId::from_uuid(Uuid::new_v4()),
    };
    let owner_b = BotOwner {
        user_scope: UserScopeId::new(),
        device: owner_a.device,
    };
    let key_1 = Uuid::new_v4();
    let key_2 = Uuid::new_v4();

    let id_a1 = deterministic_bot_id(owner_a, key_1);
    let face_a1 = deterministic_bot_avatar(owner_a, key_1);
    assert_eq!(id_a1, deterministic_bot_id(owner_a, key_1));
    assert_eq!(face_a1, deterministic_bot_avatar(owner_a, key_1));
    assert!(face_a1 < BOT_AVATAR_COUNT);
    let encoded_id = serde_json::to_value(koru_ai_core::bots::BotId::from_uuid(id_a1)).unwrap();
    let decoded_id: koru_ai_core::bots::BotId = serde_json::from_value(encoded_id).unwrap();
    assert_eq!(decoded_id.as_uuid(), id_a1);

    assert_ne!(id_a1, deterministic_bot_id(owner_b, key_1));
    assert_ne!(id_a1, deterministic_bot_id(owner_a, key_2));
}

#[test]
fn create_once_and_replay_survives_settings_locale_and_restart_changes() {
    let h = CreationHarness::new();
    let key = Uuid::new_v4();
    let defaults = FakeDefaults::with(Some("agent-claude"), koru_i18n::Lang::En);

    // 1. Initial creation succeeds with expected defaults and deterministic identity/face.
    let gw1 = h.gateway();
    let created = decode_creation(gw1.mcp_create_bot(
        &defaults,
        McpCreateBotParams {
            workspace: h.home,
            name: "  Scout  ".into(),
            role: Some("Monitor weekly status updates.".into()),
            idempotency_key: key,
        },
    ));
    assert_eq!(created.stage, BotCreationStage::Completed);
    assert_eq!(created.phase, BotCreationPhase::RoleVerified);
    assert_eq!(created.request_id.as_uuid(), key);
    assert_eq!(
        created.bot_id.as_uuid(),
        deterministic_bot_id(h.authority.owner, key)
    );
    let bot = created.bot.as_ref().expect("completed bot projection");
    assert_eq!(bot.config.name, "Scout");
    assert_eq!(
        bot.config.avatar,
        Some(deterministic_bot_avatar(h.authority.owner, key))
    );
    assert_eq!(bot.config.model.provider.as_str(), "agent-claude");
    assert_eq!(bot.config.model.requested_model, AGENT_DEFAULT_MODEL);
    assert_eq!(bot.config.model.default_reasoning, ReasoningChoice::Default);
    assert_eq!(bot.access, BotAccess::Default);
    assert!(bot.selected_pages.is_empty());
    assert!(created.role_page.is_some());
    assert_eq!(h.authority.role_writes.load(Ordering::Relaxed), 1);
    let creates_after_first = h.fs.creates.load(Ordering::Relaxed);
    assert!(creates_after_first >= 1);
    assert_eq!(defaults.resolve_calls.load(Ordering::Relaxed), 1);

    // 2. Change settings (disable all agents!), change locale to Japanese, and
    //    reconstruct a fresh Gateway (simulating worker restart). Replay with the
    //    same normalized intent must return the original frozen Bot without
    //    re-resolving defaults or writing a second page/folder.
    *defaults.agent.lock().unwrap() = None;
    *defaults.lang.lock().unwrap() = koru_i18n::Lang::Ja;
    let gw2 = h.gateway();
    let replayed = decode_creation(gw2.mcp_create_bot(
        &defaults,
        McpCreateBotParams {
            workspace: h.home,
            name: "Scout".into(),
            role: Some("Monitor weekly status updates.".into()),
            idempotency_key: key,
        },
    ));
    assert_eq!(replayed.stage, BotCreationStage::Completed);
    assert_eq!(replayed.bot_id, created.bot_id);
    assert_eq!(replayed.role_page, created.role_page);
    let replayed_bot = replayed.bot.as_ref().unwrap();
    assert_eq!(replayed_bot.config.model.provider.as_str(), "agent-claude");
    assert_eq!(replayed_bot.config.avatar, bot.config.avatar);
    assert_eq!(defaults.resolve_calls.load(Ordering::Relaxed), 1);
    assert_eq!(h.authority.role_writes.load(Ordering::Relaxed), 1);
    assert_eq!(h.fs.creates.load(Ordering::Relaxed), creates_after_first);

    // 3. Changed name, role, or workspace under the same idempotency_key conflicts.
    for (changed_name, changed_role) in [
        ("OtherBot", Some("Monitor weekly status updates.".into())),
        ("Scout", Some("Different role".into())),
        ("Scout", None),
    ] {
        let reply = gw2.mcp_create_bot(
            &defaults,
            McpCreateBotParams {
                workspace: h.home,
                name: changed_name.into(),
                role: changed_role,
                idempotency_key: key,
            },
        );
        assert!(
            matches!(reply, ServiceReply::Err { ref code, .. } if code == "conflict"),
            "changed intent must conflict, got {reply:?}"
        );
    }

    // 4. Authorization is still enforced on replay.
    h.authority.allow_workspace.store(false, Ordering::Relaxed);
    let denied = gw2.mcp_create_bot(
        &defaults,
        McpCreateBotParams {
            workspace: h.home,
            name: "Scout".into(),
            role: Some("Monitor weekly status updates.".into()),
            idempotency_key: key,
        },
    );
    assert!(
        matches!(denied, ServiceReply::Err { ref code, .. } if code == "not_allowed"),
        "revoked workspace must fail even on replay, got {denied:?}"
    );
}

#[test]
fn no_agent_configured_fails_before_reserving_any_work() {
    let h = CreationHarness::new();
    let gw = h.gateway();
    let defaults = FakeDefaults::with(None, koru_i18n::Lang::En);
    let key = Uuid::new_v4();

    let reply = gw.mcp_create_bot(
        &defaults,
        McpCreateBotParams {
            workspace: h.home,
            name: "Scout".into(),
            role: None,
            idempotency_key: key,
        },
    );
    match reply {
        ServiceReply::Err { code, message, .. } => {
            assert_eq!(code, "no_agent_configured");
            assert!(
                message.contains("Agent Settings"),
                "error should point to Agent Settings: {message}"
            );
        }
        other => panic!("expected no_agent_configured, got {other:?}"),
    }
    assert_eq!(h.pending_count(), 0, "no creation record may be reserved");
    assert_eq!(h.fs.creates.load(Ordering::Relaxed), 0);
    assert_eq!(h.authority.role_writes.load(Ordering::Relaxed), 0);
}

#[test]
fn concurrent_first_attempts_converge_atomically_on_winning_frozen_defaults() {
    let h = CreationHarness::new();
    let key = Uuid::new_v4();
    let owner = h.authority.owner;

    // Simulate Caller A winning Begin with agent-claude and English title,
    // while Caller B simultaneously runs Check (seeing None) -> resolves
    // agent-codex + German title -> calls Begin -> hits Error::Conflict ->
    // re-checks public source_hash and converges on Caller A's frozen record.
    let db = h.db.clone();
    let winner_inserted = Arc::new(AtomicBool::new(false));
    let winner_flag = winner_inserted.clone();
    let winner_home = h.home;

    let mut gw = h.gateway();
    let real_creation = gw.creation.clone();
    gw.creation = Arc::new(move |request| {
        // Intercept Caller B's first Check: return None, then immediately insert
        // Caller A's winning Begin record with different defaults (agent-claude +
        // English title) before Caller B calls Begin with agent-codex + German!
        if matches!(request.command, c::Command::Check { .. })
            && !winner_flag.swap(true, Ordering::SeqCst)
        {
            let source_hash =
                mcp_create_source_hash(owner, winner_home, "ConcurrentBot", "Check PRs", key)
                    .unwrap();
            let winner_bot = deterministic_bot_id(owner, key);
            let winner_avatar = Some(deterministic_bot_avatar(owner, key));
            let winner_config = BotCreationConfig {
                name: "ConcurrentBot".into(),
                model: ModelSelection {
                    provider: AiProviderId::parse("agent-claude").unwrap(),
                    requested_model: AGENT_DEFAULT_MODEL.into(),
                    default_reasoning: ReasoningChoice::Default,
                },
                mode: None,
                fast: None,
                avatar: winner_avatar,
            };
            let configuration = configured(&winner_config, None).unwrap();
            let title = koru_i18n::t(koru_i18n::Lang::En, koru_i18n::Key::BotsRole).to_owned();
            let seed = koru_import_markdown::document_snapshot(
                koru_core::WorkspaceId::from_uuid(winner_home.as_uuid()),
                &title,
                "Check PRs",
            )
            .unwrap();
            let mut guard = db.lock().unwrap();
            c::handle(
                &mut guard,
                c::Request {
                    owner: owner.user_scope.to_storage(),
                    sender: format!("person:{}", owner.user_scope.to_storage()),
                    command: c::Command::Begin {
                        maker: None,
                        request: key,
                        source_hash,
                        bot: winner_bot,
                        definition: person::Definition {
                            name: "ConcurrentBot".into(),
                            avatar: winner_avatar,
                            configuration,
                            role: None,
                            knowledge: vec![],
                            memory: None,
                            access: koru_delegate_core::CapturedBotPolicy {
                                workspace: winner_home,
                                destination: winner_home,
                                access: koru_delegate_core::BotAccess::Default,
                                selected_pages: Default::default(),
                                connections: Default::default(),
                            },
                        },
                        authored: Some(c::AuthoredRole {
                            title,
                            source_hash: blake3::hash(b"Check PRs").to_hex().to_string(),
                        }),
                        seed: Some(seed),
                    },
                },
                1_700_000_000_000,
            )
            .unwrap();
            return Ok(c::Reply::Record(None));
        }
        (real_creation)(request)
    });

    // Caller B resolves different defaults (agent-codex + German locale).
    let loser_defaults = FakeDefaults::with(Some("agent-codex"), koru_i18n::Lang::De);
    let result = decode_creation(gw.mcp_create_bot(
        &loser_defaults,
        McpCreateBotParams {
            workspace: h.home,
            name: "ConcurrentBot".into(),
            role: Some("Check PRs".into()),
            idempotency_key: key,
        },
    ));

    assert_eq!(result.stage, BotCreationStage::Completed);
    let bot = result.bot.expect("completed bot");
    // Must adopt Caller A's frozen winner defaults (`agent-claude`), NOT Caller B's (`agent-codex`)!
    assert_eq!(bot.config.model.provider.as_str(), "agent-claude");
    assert_eq!(bot.id.as_uuid(), deterministic_bot_id(owner, key));
}

#[test]
fn incomplete_creation_reports_retained_phase_reason_and_unconfirmed_role_page_honestly() {
    let h = CreationHarness::new();
    h.authority.fail_role_page.store(true, Ordering::Relaxed);
    let gw = h.gateway();
    let defaults = FakeDefaults::with(Some("agent-claude"), koru_i18n::Lang::Es);
    let key = Uuid::new_v4();

    let result = decode_creation(gw.mcp_create_bot(
        &defaults,
        McpCreateBotParams {
            workspace: h.home,
            name: "Scout".into(),
            role: None,
            idempotency_key: key,
        },
    ));

    assert_eq!(result.stage, BotCreationStage::Incomplete);
    assert_eq!(result.phase, BotCreationPhase::RolePending);
    assert_eq!(result.reason, Some(BotCreationReason::RoleUnavailable));
    assert!(result.retryable);
    assert!(result.role_page.is_some());
    assert!(result.role_page_unconfirmed);
    assert!(result.folder_binding.is_some());
    assert!(result.bot.is_none());
}

#[test]
fn pending_interrupted_creation_resumes_and_completes_on_replay() {
    let h = CreationHarness::new();
    let owner = h.authority.owner;
    let key = Uuid::new_v4();

    // Seed an interrupted creation record (Intent phase, no failure — simulating
    // crash right after Begin before folder/Role steps ran).
    let source_hash = mcp_create_source_hash(owner, h.home, "ResumeBot", "", key).unwrap();
    let bot_id = deterministic_bot_id(owner, key);
    let avatar = Some(deterministic_bot_avatar(owner, key));
    let config = BotCreationConfig {
        name: "ResumeBot".into(),
        model: ModelSelection {
            provider: AiProviderId::parse("agent-claude").unwrap(),
            requested_model: AGENT_DEFAULT_MODEL.into(),
            default_reasoning: ReasoningChoice::Default,
        },
        mode: None,
        fast: None,
        avatar,
    };
    let configuration = configured(&config, None).unwrap();
    let title = koru_i18n::t(koru_i18n::Lang::Fr, koru_i18n::Key::BotsRole).to_owned();
    let seed = koru_import_markdown::document_snapshot(
        koru_core::WorkspaceId::from_uuid(h.home.as_uuid()),
        &title,
        "",
    )
    .unwrap();
    {
        let mut db = h.db.lock().unwrap();
        c::handle(
            &mut db,
            c::Request {
                owner: owner.user_scope.to_storage(),
                sender: format!("person:{}", owner.user_scope.to_storage()),
                command: c::Command::Begin {
                    maker: None,
                    request: key,
                    source_hash,
                    bot: bot_id,
                    definition: person::Definition {
                        name: "ResumeBot".into(),
                        avatar,
                        configuration,
                        role: None,
                        knowledge: vec![],
                        memory: None,
                        access: koru_delegate_core::CapturedBotPolicy {
                            workspace: h.home,
                            destination: h.home,
                            access: koru_delegate_core::BotAccess::Default,
                            selected_pages: Default::default(),
                            connections: Default::default(),
                        },
                    },
                    authored: Some(c::AuthoredRole {
                        title,
                        source_hash: blake3::hash(b"").to_hex().to_string(),
                    }),
                    seed: Some(seed),
                },
            },
            1_700_000_000_000,
        )
        .unwrap();
    }

    // Reconstruct a fresh gateway with NO configured agent and different locale;
    // replay with same intent must advance the frozen Intent record to Completed.
    let gw = h.gateway();
    let no_agents = FakeDefaults::with(None, koru_i18n::Lang::En);
    let resumed = decode_creation(gw.mcp_create_bot(
        &no_agents,
        McpCreateBotParams {
            workspace: h.home,
            name: "ResumeBot".into(),
            role: None,
            idempotency_key: key,
        },
    ));
    assert_eq!(resumed.stage, BotCreationStage::Completed);
    assert_eq!(resumed.bot_id.as_uuid(), bot_id);
    assert_eq!(
        resumed.bot.as_ref().unwrap().config.model.provider.as_str(),
        "agent-claude"
    );
    assert_eq!(no_agents.resolve_calls.load(Ordering::Relaxed), 0);
}

#[test]
fn create_with_role_seeds_opening_message_idempotently_and_empty_role_does_not() {
    let h = CreationHarness::new();
    let gw = h.gateway();
    let defaults = FakeDefaults::with(Some("agent-claude"), koru_i18n::Lang::En);

    let read_words = |thread: Uuid| -> Vec<(Uuid, String)> {
        let scope = h.authority.owner.user_scope.to_storage();
        let reply = (gw.call)(person::Request {
            profile: None,
            owner: scope.clone(),
            sender: format!("person:{scope}"),
            command: person::Command::Read {
                query: person::Query::History { thread, after: 0 },
            },
        })
        .unwrap();
        let messages: Vec<koru_bots_engine::messages::Message> =
            serde_json::from_value(reply.0).unwrap();
        messages
            .into_iter()
            .filter(|m| m.kind == "words")
            .map(|m| (m.id, m.content.body))
            .collect()
    };

    // 1. Non-empty role seeds the main conversation with the trimmed role text.
    let key_with_role = Uuid::new_v4();
    let created = decode_creation(gw.mcp_create_bot(
        &defaults,
        McpCreateBotParams {
            workspace: h.home,
            name: "Builder".into(),
            role: Some("  Build features and bring a plan and diff to Arlo.  ".into()),
            idempotency_key: key_with_role,
        },
    ));
    let main_thread = created.bot.as_ref().unwrap().main_chat.as_uuid();
    let first_pass = read_words(main_thread);
    assert_eq!(first_pass.len(), 1);
    assert_eq!(
        first_pass[0].1,
        "Build features and bring a plan and diff to Arlo."
    );

    // 2. Replaying the same create_bot call never duplicates the opening message.
    let replayed = decode_creation(gw.mcp_create_bot(
        &defaults,
        McpCreateBotParams {
            workspace: h.home,
            name: "Builder".into(),
            role: Some("  Build features and bring a plan and diff to Arlo.  ".into()),
            idempotency_key: key_with_role,
        },
    ));
    assert_eq!(replayed.bot_id, created.bot_id);
    assert_eq!(read_words(main_thread), first_pass);

    // 3. Empty or omitted role leaves the main conversation empty (for quick setup).
    let key_empty = Uuid::new_v4();
    let empty_bot = decode_creation(gw.mcp_create_bot(
        &defaults,
        McpCreateBotParams {
            workspace: h.home,
            name: "BlankBot".into(),
            role: None,
            idempotency_key: key_empty,
        },
    ));
    let empty_thread = empty_bot.bot.as_ref().unwrap().main_chat.as_uuid();
    assert!(read_words(empty_thread).is_empty());
}
