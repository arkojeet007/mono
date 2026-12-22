// SPDX-License-Identifier: MPL-2.0
use super::*;
use koru_ai_core::{
    ProfileId, WorkspaceId,
    bots::{BotAuthoritySnapshot, BotOwner},
};
use std::sync::{
    Mutex,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};
use uuid::Uuid;
mod metrics;

struct Authority {
    owner: BotOwner,
    home: WorkspaceId,
    page_live: AtomicBool,
    workspace_revoked: AtomicBool,
    owner_moved: AtomicBool,
    reads: AtomicUsize,
}
impl BotAuthority for Authority {
    fn owner(&self) -> Result<BotOwner, BotError> {
        self.reads.fetch_add(1, Ordering::Relaxed);
        Ok(self.owner)
    }
    fn workspace(&self, workspace: WorkspaceId) -> Result<ProfileId, BotError> {
        if workspace == self.home && !self.workspace_revoked.load(Ordering::Relaxed) {
            Ok(ProfileId::from_uuid(Uuid::new_v4()))
        } else {
            Err(BotError::Forbidden)
        }
    }
    fn profile_workspaces(
        &self,
        owner: BotOwner,
        workspace: WorkspaceId,
    ) -> Result<(ProfileId, Vec<WorkspaceId>), BotError> {
        if self.owner_moved.load(Ordering::Relaxed) || self.owner != owner {
            return Err(BotError::Forbidden);
        }
        Ok((self.workspace(workspace)?, vec![self.home]))
    }
    fn page(&self, page: &BotPage) -> Result<(), BotError> {
        if page.workspace == self.home && self.page_live.load(Ordering::Relaxed) {
            Ok(())
        } else {
            Err(BotError::NotFound)
        }
    }
    fn inspect(
        &self,
        workspaces: &[WorkspaceId],
        pages: &[BotPage],
    ) -> Result<BotAuthoritySnapshot, BotError> {
        let mut owner = self.owner;
        if self.owner_moved.load(Ordering::Relaxed) {
            owner.user_scope = koru_store_core::UserScopeId::from_uuid(Uuid::new_v4());
        }
        Ok(BotAuthoritySnapshot {
            owner,
            workspaces: workspaces
                .iter()
                .map(|id| (*id, self.workspace(*id)))
                .collect(),
            pages: pages
                .iter()
                .map(|page| (page.clone(), self.page(page)))
                .collect(),
        })
    }
}
struct Fixture {
    gateway: Gateway,
    authority: Arc<Authority>,
    changed: Arc<AtomicUsize>,
    receipt: Arc<Mutex<Value>>,
    command: Command,
}
impl Fixture {
    fn new() -> Self {
        let home = WorkspaceId::from_uuid(Uuid::new_v4());
        let authority = Arc::new(Authority {
            owner: BotOwner {
                user_scope: koru_store_core::UserScopeId::from_uuid(Uuid::new_v4()),
                device: koru_delegate_core::DeviceId::new(),
            },
            home,
            page_live: AtomicBool::new(true),
            workspace_revoked: AtomicBool::new(false),
            owner_moved: AtomicBool::new(false),
            reads: AtomicUsize::new(0),
        });
        let changed = Arc::new(AtomicUsize::new(0));
        let counter = changed.clone();
        let receipt = Arc::new(Mutex::new(Value::Null));
        let retained = receipt.clone();
        let scope = authority.owner.user_scope.to_storage();
        let gateway = Gateway {
            engine_status: Arc::new(|| Err(Error::EngineUnavailable)),
            metrics_permits: Arc::new(tokio::sync::Semaphore::new(4)),
            attachments: Arc::new(|_| Err(Error::EngineUnavailable)),
            files: Arc::new(attachments::files::Native),
            capacity: capacity::Refresh::new(Arc::new(|| Ok(()))),
            creation: Arc::new(|_| Err(Error::EngineUnavailable)),
            root: std::path::PathBuf::new(),
            folders: Arc::new(koru_bots_engine::folders::Native),
            authority: authority.clone(),
            permits: Arc::new(tokio::sync::Semaphore::new(8)),
            call: Arc::new(move |request| {
                assert_eq!(request.owner, scope);
                assert_eq!(request.sender, format!("person:{scope}"));
                if let Command::Change {
                    action: Change::CreateRoom { workspace, .. },
                    ..
                } = &request.command
                {
                    let proof = request.profile.as_ref().expect("current Room profile");
                    assert_eq!(proof.workspace, *workspace);
                    assert_eq!(proof.homes, [*workspace]);
                }
                match request.command {
                    Command::Read {
                        query: Query::ChangeReceipt { .. },
                    } => Ok(person::Reply(retained.lock().unwrap().clone())),
                    Command::Change { .. } => {
                        counter.fetch_add(1, Ordering::Relaxed);
                        let response =
                            serde_json::json!({"answer":{"accepted":true},"replayed":false});
                        *retained.lock().unwrap() =
                            serde_json::json!({"answer":{"accepted":true},"replayed":true});
                        Ok(person::Reply(response))
                    }
                    _ => panic!("unexpected request"),
                }
            }),
        };
        let command = Command::Change {
            id: Uuid::new_v4(),
            action: Change::Create {
                bot: Uuid::new_v4(),
                definition: person::Definition {
                    name: "synthetic".into(),
                    avatar: None,
                    configuration: koru_bots_engine::configuration::Configuration {
                        fresh_session: false,
                        folder_since_ms: None,
                        switched_at_ms: None,
                        provider: "claude-acp".parse().unwrap(),
                        selection: Default::default(),
                        working_folder: None,
                    },
                    access: koru_delegate_core::CapturedBotPolicy {
                        workspace: home,
                        destination: home,
                        access: koru_delegate_core::BotAccess::Default,
                        selected_pages: Default::default(),
                        connections: Default::default(),
                    },
                    role: Some(Uuid::new_v4()),
                    knowledge: vec![],
                    memory: None,
                },
            },
        };
        Self {
            gateway,
            authority,
            changed,
            receipt,
            command,
        }
    }
    fn principal() -> GatewayPrincipal {
        GatewayPrincipal {
            label: "first-party".into(),
            scopes: vec!["bots.manage".into()],
        }
    }
}
#[tokio::test]
async fn status_probes_only_for_visible_references_from_a_bots_manager() {
    use axum::{Router, body::Body, http::Request, routing::get};
    use koru_api_wire::{DomainReadiness, GatewayStatus};
    use tower::ServiceExt;

    let calls = Arc::new(AtomicUsize::new(0));
    let counter = calls.clone();
    let boot = Uuid::new_v4();
    let mut gateway = Fixture::new().gateway;
    gateway.engine_status = Arc::new(move || {
        counter.fetch_add(1, Ordering::Relaxed);
        Ok(EngineStatus {
            boot: boot.to_string(),
            assignment: 37,
            capabilities: vec![
                "bots.create_room".into(),
                "bots.queue".into(),
                "bots.importance".into(),
                "bots.history".into(),
                "bots.threads".into(),
                "bots.unknown".into(),
            ],
            metrics: Some((11, 12)),
        })
    });
    let input = crate::StatusInput {
        ready: Some(GatewayStatus {
            api_version: koru_api_wire::API_VERSION,
            capabilities: vec![],
            channel: "test".into(),
            started_at: 0,
            gateway: DomainReadiness::Ready,
            store: DomainReadiness::Ready,
            ai: DomainReadiness::Ready,
            engine_boot: None,
            assign_summary_rev: None,
            metrics_supported: None,
            metrics_rev: None,
            metrics_live_rev: None,
        }),
        bots: Some(Arc::new(gateway)),
    };
    let app = Router::new()
        .route("/v1/status", get(crate::status))
        .with_state(input);
    for (manage, opted) in [(true, false), (false, false), (false, true), (true, true)] {
        let mut principal = Fixture::principal();
        if !manage {
            principal.scopes = vec!["bots.read".into()];
        }
        let mut req = Request::get("/v1/status").extension(principal);
        if opted {
            req = req.header("X-Koru-Assignment-Status", "1");
        }
        let response = app
            .clone()
            .oneshot(req.body(Body::empty()).unwrap())
            .await
            .unwrap();
        if opted && !manage {
            assert_eq!(response.status(), StatusCode::FORBIDDEN);
            assert_eq!(calls.load(Ordering::Relaxed), 0);
            let bytes = axum::body::to_bytes(response.into_body(), 4096)
                .await
                .unwrap();
            let error: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(error["code"], "forbidden");
            continue;
        }
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), 4096)
            .await
            .unwrap();
        let status: GatewayStatus = serde_json::from_slice(&bytes).unwrap();
        let expected = manage && opted;
        assert_eq!(status.engine_boot, expected.then(|| boot.to_string()));
        assert_eq!(status.assign_summary_rev, expected.then_some(37));
        assert_eq!(
            status.capabilities,
            if expected {
                vec![
                    "bots.create_room",
                    "bots.queue",
                    "bots.importance",
                    "bots.history",
                    "bots.threads",
                ]
            } else {
                vec![]
            }
        );
        assert_eq!(status.metrics_supported, None);
        assert_eq!(status.metrics_rev, None);
        assert_eq!(status.metrics_live_rev, None);
        assert_eq!(calls.load(Ordering::Relaxed), usize::from(expected));
    }
}

#[test]
fn create_room_rechecks_workspace_before_returning_a_receipt() {
    let f = Fixture::new();
    let lead = Uuid::new_v4();
    let action = Change::CreateRoom {
        workspace: f.authority.home.as_uuid(),
        title: "Planning".into(),
        bots: vec![lead, Uuid::new_v4()],
        lead,
    };
    let id = Uuid::new_v4();
    let command = Command::Change {
        id,
        action: action.clone(),
    };
    let principal = Fixture::principal();
    f.gateway.execute(&principal, command.clone()).unwrap();
    f.authority.workspace_revoked.store(true, Ordering::Relaxed);
    for request in [
        command,
        Command::Read {
            query: Query::ChangeReceipt { id, action },
        },
    ] {
        assert_eq!(
            f.gateway.execute(&principal, request).err(),
            Some(Error::NotAllowed)
        );
    }
    assert_eq!(f.changed.load(Ordering::Relaxed), 1);
}

#[test]
fn queue_wire_accepts_full_marks_and_escaped_waiting_pages() {
    use koru_ai_core::bots::queue::*;
    use koru_ai_wire::bot_routines::{Command as Request, Response};
    let mut f = Fixture::new();
    let workspace = f.authority.home;
    let stamp = Stamp {
        membership: None,
        engine_boot: Uuid::new_v4(),
        assign_summary_rev: 17,
    };
    let bot = Some(Uuid::new_v4());
    let thread = Uuid::new_v4();
    let mark = move |n| GroupMark {
        bot,
        mark: Mark::Card(CardId::Pause {
            target: Uuid::from_u128(n),
            thread,
        }),
    };
    f.gateway.call = Arc::new(move |request| {
        let page = match request.command {
            Command::Read {
                query: Query::Marks(_),
            } => serde_json::to_value(MarksPage {
                stamp,
                marks: (1..=4096).map(mark).collect(),
                next: Some(MarksCursor {
                    stamp,
                    after: mark(4096),
                }),
            }),
            Command::Read {
                query: Query::Waiting(_),
            } => serde_json::to_value(Rows {
                stamp,
                total: Count {
                    to_answer: 200,
                    to_read: 0,
                },
                groups: vec![],
                listed: vec![],
                routines: vec![],
                next: None,
                rows: (1..=200)
                    .map(|i| Row {
                        first: Address {
                            order: Order {
                                level: Level::Normal,
                                to_read: false,
                                at_ms: 13,
                                id: CardId::Question(Uuid::from_u128(i)),
                            },
                            bot,
                            thread,
                            room: false,
                            routine: None,
                            result_sequence: None,
                        },
                        title: String::from_utf8(vec![1; 128]).unwrap(),
                        preview: String::from_utf8(vec![1; 180]).unwrap(),
                        count: 1,
                    })
                    .collect(),
            }),
            Command::Read {
                query: Query::WaitingCards(_),
            } => serde_json::to_value(Cards {
                stamp,
                gone: false,
                next: None,
                cards: (1..=16)
                    .map(|i| {
                        let run = Uuid::from_u128(i);
                        Card {
                            address: Address {
                                order: Order {
                                    level: Level::Normal,
                                    to_read: true,
                                    at_ms: 13,
                                    id: CardId::Result(run),
                                },
                                bot,
                                thread,
                                room: false,
                                routine: Some(thread),
                                result_sequence: Some(i as u64),
                            },
                            item: serde_json::json!({
                                "occurrence":run,
                                "routine":thread,
                                "name":"Briefing",
                                "card":run,
                                "reply":run,
                                "published_at_ms":13,
                                "review":"pending",
                                "preview":"界".repeat(5200),
                                "truncated":true,
                                "revision":1,
                            }),
                        }
                    })
                    .collect(),
            }),
            _ => panic!("unexpected queue command"),
        }
        .unwrap();
        assert!(serde_json::to_vec(&page).unwrap().len() < 1_048_576);
        Ok(person::Reply(page))
    });
    let call = |command: Request| {
        let request = serde_json::from_slice(&serde_json::to_vec(&command).unwrap()).unwrap();
        let answer = f
            .gateway
            .routine_command(&Fixture::principal(), request)
            .unwrap();
        serde_json::from_slice::<Response>(&serde_json::to_vec(&answer).unwrap()).unwrap()
    };
    let Response::Marks { page } = call(Request::Marks(Marks {
        include_global: false,
        workspace,
        groups: vec![bot],
        cursor: None,
    })) else {
        panic!()
    };
    assert_eq!(page.marks.len(), 4096);
    assert_eq!(page.next.unwrap().after, mark(4096));
    let Response::Waiting { page } = call(Request::Waiting(Waiting {
        include_global: false,
        workspace,
        filter: None,
        cursor: None,
    })) else {
        panic!()
    };
    assert_eq!(page.rows.len(), 200);
    assert_eq!(page.rows[199].preview.len(), 180);
    assert_eq!(page.stamp, stamp);
    let Response::WaitingCards { page } = call(Request::WaitingCards(WaitingCards {
        include_global: false,
        workspace,
        filter: None,
        start: None,
        cursor: None,
    })) else {
        panic!()
    };
    assert_eq!(page.cards.len(), 16);
    assert_eq!(page.cards[15].item.occurrence, Uuid::from_u128(16));
    let bytes = serde_json::to_vec(&page).unwrap().len();
    assert!((250_000..262_144).contains(&bytes));
}

#[tokio::test]
async fn settled_card_is_a_typed_nonretryable_thread_conflict() {
    let response = window::readiness::Refusal::Engine(Error::AlreadySettled).response(false);
    assert_eq!(response.status(), StatusCode::CONFLICT);
    let bytes = axum::body::to_bytes(response.into_body(), 1024)
        .await
        .unwrap();
    let failure: koru_ai_wire::Failure = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(failure.code, "already_settled");
    assert!(!failure.retryable);
}

#[test]
fn read_run_and_unvouched_callers_cannot_reach_the_owner_carrier() {
    let f = Fixture::new();
    for scopes in [
        vec![],
        vec!["bots.read".into()],
        vec!["bots.run".into()],
        vec!["ai.chat".into()],
    ] {
        assert_eq!(
            f.gateway
                .execute(
                    &GatewayPrincipal {
                        label: "synthetic".into(),
                        scopes
                    },
                    f.command.clone()
                )
                .err(),
            Some(Error::NotAllowed)
        );
    }
    assert_eq!(f.authority.reads.load(Ordering::Relaxed), 0);
}
#[test]
fn fresh_page_checks_precede_creation_but_a_retained_receipt_survives_page_removal() {
    let f = Fixture::new();
    f.authority.page_live.store(false, Ordering::Relaxed);
    assert_eq!(
        f.gateway
            .execute(&Fixture::principal(), f.command.clone())
            .err(),
        Some(Error::NotAllowed)
    );
    assert_eq!(f.changed.load(Ordering::Relaxed), 0);
    f.authority.page_live.store(true, Ordering::Relaxed);
    assert_eq!(
        f.gateway
            .execute(&Fixture::principal(), f.command.clone())
            .unwrap()["replayed"],
        false
    );
    f.authority.page_live.store(false, Ordering::Relaxed);
    assert_eq!(
        f.gateway
            .execute(&Fixture::principal(), f.command.clone())
            .unwrap(),
        *f.receipt.lock().unwrap()
    );
    assert_eq!(f.changed.load(Ordering::Relaxed), 1);
}
#[test]
fn an_owner_change_during_store_inspection_never_commits() {
    let f = Fixture::new();
    f.authority.owner_moved.store(true, Ordering::Relaxed);
    assert_eq!(
        f.gateway
            .execute(&Fixture::principal(), f.command.clone())
            .err(),
        Some(Error::NotAllowed)
    );
    assert_eq!(f.changed.load(Ordering::Relaxed), 0);
}
#[test]
fn public_command_has_no_sender_or_bootstrap_authority_and_route_uses_vouched_scope() {
    let f = Fixture::new();
    let mut body = serde_json::to_value(&f.command).unwrap();
    body["owner"] = serde_json::json!("spoofed");
    assert!(serde_json::from_value::<Command>(body).is_err());
    let route = crate::ai::ROUTES
        .iter()
        .find(|r| r.operation_id == "bots_engine_command")
        .unwrap();
    assert_eq!(route.scope, koru_ai_api::AiScope::ManageBots);
    assert!(
        !crate::effective_scopes(&["bots.manage".into()], crate::Admission::Ordinary)
            .contains(&"bots.manage".into())
    );
}

struct Folders {
    root: std::path::PathBuf,
    project: std::path::PathBuf,
    available: AtomicBool,
}
impl Folders {
    fn new() -> Self {
        let base = if cfg!(windows) {
            std::path::PathBuf::from(r"C:\synthetic")
        } else {
            std::path::PathBuf::from("/synthetic")
        };
        Self {
            root: base.join("data"),
            project: base.join("project"),
            available: AtomicBool::new(true),
        }
    }
}
impl koru_bots_engine::folders::Folders for Folders {
    fn canonical(&self, path: &std::path::Path) -> std::io::Result<std::path::PathBuf> {
        if path == self.project && !self.available.load(Ordering::Relaxed) {
            return Err(std::io::ErrorKind::NotFound.into());
        }
        if path.file_name().is_some_and(|name| name == "alias") {
            Ok(self.project.clone())
        } else {
            Ok(path.to_owned())
        }
    }
    fn directory(&self, _: &std::path::Path) -> std::io::Result<bool> {
        Ok(true)
    }
    fn occupied(&self, _: &std::path::Path) -> std::io::Result<bool> {
        panic!("configuration must not create")
    }
    fn create(&self, _: &std::path::Path) -> std::io::Result<()> {
        panic!("configuration must not create")
    }
    fn empty(&self, _: &std::path::Path) -> std::io::Result<bool> {
        panic!("selected folders may contain work")
    }
}

#[test]
fn configuration_uses_shared_faces_and_requires_canonical_existing_nonreserved_folder() {
    let mut f = Fixture::new();
    let folders = Arc::new(Folders::new());
    f.gateway.root = folders.root.clone();
    f.gateway.folders = folders.clone();
    let Command::Change {
        action: Change::Create { definition, .. },
        ..
    } = &f.command
    else {
        panic!()
    };
    let mut config = definition.configuration.clone();
    assert_eq!(
        f.gateway
            .configuration(&config, Some(koru_ai_core::bots::BOT_AVATAR_COUNT))
            .err(),
        Some(Error::InvalidRequest)
    );
    config.working_folder = Some(folders.project.to_str().unwrap().into());
    assert!(f.gateway.configuration(&config, Some(7)).is_ok());
    config.working_folder = Some(
        folders
            .project
            .with_file_name("alias")
            .to_str()
            .unwrap()
            .into(),
    );
    assert_eq!(
        f.gateway.configuration(&config, None).err(),
        Some(Error::InvalidRequest)
    );
    config.working_folder = Some(folders.root.join("store").to_str().unwrap().into());
    assert_eq!(
        f.gateway.configuration(&config, None).err(),
        Some(Error::NotAllowed)
    );
    config.working_folder = Some("relative".into());
    assert_eq!(
        f.gateway.configuration(&config, None).err(),
        Some(Error::InvalidRequest)
    );
}

#[test]
fn committed_configuration_retry_does_not_reopen_a_removed_folder() {
    let mut f = Fixture::new();
    let folders = Arc::new(Folders::new());
    f.gateway.root = folders.root.clone();
    f.gateway.folders = folders.clone();
    let Command::Change {
        action: Change::Create { definition, .. },
        ..
    } = &mut f.command
    else {
        panic!()
    };
    definition.configuration.working_folder = Some(folders.project.to_str().unwrap().into());
    f.gateway
        .execute(&Fixture::principal(), f.command.clone())
        .unwrap();
    folders.available.store(false, Ordering::Relaxed);
    assert_eq!(
        f.gateway
            .execute(&Fixture::principal(), f.command.clone())
            .unwrap()["replayed"],
        true
    );
    assert_eq!(f.changed.load(Ordering::Relaxed), 1);
}

#[tokio::test]
async fn window_failures_keep_existing_ui_codes_and_retryability() {
    for (error, code, retryable) in [
        (Error::Conflict, "request_conflict", false),
        (Error::RevisionConflict, "revision_conflict", false),
        (Error::TeamRevisionConflict, "team_revision_conflict", false),
        (Error::FolderFrozen, "folder_locked", false),
        (Error::TurnRunning, "bot_working", false),
        (Error::NotAllowed, "wrong_owner", false),
        (
            Error::CloudThreadsUnavailable,
            "cloud_threads_unavailable",
            false,
        ),
        (Error::EngineUnavailable, "bot_unavailable", true),
        (Error::SchemaTooNew, "schema_too_new", false),
    ] {
        let response = window_failed(error);
        let body = axum::body::to_bytes(response.into_body(), 4096)
            .await
            .unwrap();
        let failure: koru_ai_wire::Failure = serde_json::from_slice(&body).unwrap();
        assert_eq!(failure.code, code);
        assert_eq!(failure.retryable, retryable);
    }
}

/// A Bot in the Trash or deleted has no name to show; an engine that did not
/// answer says nothing about the Bot.
#[test]
fn a_bots_name_tells_gone_from_unreachable() {
    for gone in [Error::NotFound, Error::InTrash] {
        assert_eq!(name_of(Err(gone)), Ok(None));
    }
    assert_eq!(
        name_of(Err(Error::EngineUnavailable)),
        Err(Error::EngineUnavailable)
    );
}
