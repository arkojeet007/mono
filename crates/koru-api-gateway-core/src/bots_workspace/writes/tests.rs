// SPDX-License-Identifier: MPL-2.0
use super::*;
mod profile;
use koru_bots_engine::{
    authority::Binding,
    messages::Turn,
    operations::{Key, Lease, Recovery},
};
use koru_store_core::{DocumentId, NativeEffectBinding};

fn fixture() -> (Caller, Record) {
    let call = Call::parse(Uuid::new_v4(), "create_document".into(), b"{}").unwrap();
    let binding = Binding {
        id: Uuid::new_v4(),
        turn: Turn {
            id: Uuid::new_v4(),
            generation: 1,
            worker: Uuid::new_v4(),
            session: Uuid::new_v4(),
        },
    };
    let owner = UserScopeId::new();
    let workspace = WorkspaceId::new();
    let bot = Uuid::new_v4();
    let thread = Uuid::new_v4();
    let record = Record {
        key: Key {
            scope: owner.to_storage(),
            bot,
            thread,
            operation: Uuid::new_v4(),
        },
        prepared: operations::Prepared {
            tags: Vec::new(),
            directed: None,
            kind: NativeEffectKind::CreateDocument,
            workspace,
            document: None,
            fingerprint: [42; 32],
            expected_revision: None,
            title: "fixture".into(),
        },
        store: NativeEffectBinding {
            user_scope: owner,
            scope: format!("bots:{bot}:{thread}"),
            request_key: Uuid::new_v4(),
            workspace,
            document: DocumentId::new(),
            kind: NativeEffectKind::CreateDocument,
            request_fingerprint: [42; 32],
        },
        output: Uuid::new_v4(),
        recorded_call: binding,
        state: State::Recorded,
        lease: None,
        outcome: None,
        recovery: Recovery::default(),
    };
    (
        Caller {
            secret: Secret::parse("ab".repeat(32)).unwrap(),
            binding: binding.id,
            descriptor: call.descriptor().clone(),
        },
        record,
    )
}
#[test]
fn lost_acquire_reply_abandons_dispatch_before_c1_and_never_executes() {
    let (caller, record) = fixture();
    let boundary = Uuid::new_v4();
    let mut acquire = None;
    let mut c1 = false;
    let result = dispatch(
        boundary,
        caller,
        record.key.operation,
        record.prepared.clone(),
        |command| match command {
            Command::Record { .. } => Ok(Reply::Record(record.clone())),
            Command::Acquire { command, .. } => {
                acquire = Some(command);
                Err(Error::EngineUnavailable)
            }
            Command::ExecuteNotReceived {
                boundary: boot,
                acquire_command,
                ..
            } => {
                assert_eq!(boot, boundary);
                assert_eq!(Some(acquire_command), acquire);
                c1 = true;
                Ok(Reply::Record(record.clone()))
            }
            _ => panic!("unexpected control"),
        },
        |_| panic!("abandoned Execute dispatched"),
    );
    assert_eq!(result.err(), Some(Error::RecoveryPending));
    assert!(c1);
}
#[test]
fn pending_and_terminal_retries_never_dispatch() {
    for terminal in [false, true] {
        let (caller, record) = fixture();
        assert!(
            dispatch(
                Uuid::new_v4(),
                caller,
                record.key.operation,
                record.prepared.clone(),
                |command| match command {
                    Command::Record { .. } => Ok(Reply::Record(record.clone())),
                    Command::Acquire { .. } => Ok(Reply::Admission(if terminal {
                        Admission::Terminal(record.clone())
                    } else {
                        Admission::Pending(record.clone())
                    })),
                    _ => panic!("no reports on replay"),
                },
                |_| panic!("retry dispatched")
            )
            .is_ok()
        );
    }
}
#[test]
fn unconfirmed_dispatch_requests_recovery_instead_of_claiming_refusal() {
    let (caller, record) = fixture();
    let boundary = Uuid::new_v4();
    let mut recovering = false;
    let result = dispatch(
        boundary,
        caller,
        record.key.operation,
        record.prepared.clone(),
        |command| match command {
            Command::Record { .. } => Ok(Reply::Record(record.clone())),
            Command::Acquire { command, .. } => {
                let mut admitted = record.clone();
                admitted.state = State::Leased;
                admitted.lease = Some(Lease {
                    id: Uuid::new_v4(),
                    boundary,
                    acquire_command: command,
                    binding: record.recorded_call,
                });
                Ok(Reply::Admission(Admission::Execute(admitted)))
            }
            Command::Recover { .. } => {
                recovering = true;
                Ok(Reply::Record(record.clone()))
            }
            _ => panic!("uncertainty must not report refusal"),
        },
        |_| {
            Err(NativeWriteError::Unconfirmed(koru_mcp_server::ToolError {
                code: "native_store_unavailable".into(),
                message: String::new(),
                details: None,
            }))
        },
    );
    assert_eq!(result.err(), Some(Error::RecoveryPending));
    assert!(recovering);
}

#[test]
fn execute_dispatches_once_and_reports_exact_evidence() {
    let (caller, record) = fixture();
    let boundary = Uuid::new_v4();
    let mut reports = 0;
    let result = dispatch(
        boundary,
        caller,
        record.key.operation,
        record.prepared.clone(),
        |command| match command {
            Command::Record { .. } => Ok(Reply::Record(record.clone())),
            Command::Acquire { command, .. } => {
                let mut admitted = record.clone();
                admitted.state = State::Leased;
                admitted.lease = Some(Lease {
                    id: Uuid::new_v4(),
                    boundary,
                    acquire_command: command,
                    binding: record.recorded_call,
                });
                Ok(Reply::Admission(Admission::Execute(admitted)))
            }
            Command::Report { key, outcome, .. } => {
                reports += 1;
                assert!(key == record.key);
                let Outcome::Applied { evidence, result } = &outcome else {
                    panic!("native evidence")
                };
                assert_eq!(evidence.document, record.store.document);
                assert_eq!(result["status"], "applied");
                let mut saved = record.clone();
                saved.state = State::Applied;
                saved.outcome = Some(outcome);
                Ok(Reply::Record(saved))
            }
            _ => panic!("unexpected control"),
        },
        |admitted| {
            Ok(NativeWriteEvidence {
                marker: None,
                changed: true,
                document_kind: "page".into(),
                kind: NativeWriteKind::Created,
                workspace: admitted.store.workspace,
                document: admitted.store.document,
                version: vec![2, 1, 2, 2, 4],
                title: "fixture".into(),
                confirmed_at_ms: 10,
                version_id: None,
            })
        },
    )
    .unwrap();
    assert_eq!(reports, 1);
    assert_eq!(result.state, State::Applied);
}

/// Real gateway -> native backend -> in-memory Store. The lease exchange
/// is scripted here, with the actual engine gates exercised in ledger tests.
#[test]
fn create_document_follows_the_task_and_rechecks_at_the_store() {
    use koru_bots_engine::reach::Reach;
    use koru_store_core::Timestamp;
    let memory = koru_store_server::memory::MemoryStore::open("directed-native").unwrap();
    let (owner, a, b, foreign, other) = memory
        .with_store(|store| {
            let now = Timestamp::now();
            let profile = store
                .create_profile("Profile", None, None, Default::default(), now)
                .unwrap()
                .id;
            let other = store
                .create_profile("Other", None, None, Default::default(), now)
                .unwrap()
                .id;
            let a = store.create_workspace(profile, "Acme", now).unwrap().id;
            let b = store.create_workspace(profile, "Sibling", now).unwrap().id;
            let foreign = store.create_workspace(other, "Unrelated", now).unwrap().id;
            (store.local_user_scope().unwrap(), a, b, foreign, other)
        })
        .unwrap();
    let (caller, record) = fixture();
    let boundary = Boundary {
        state: std::sync::Weak::new(),
        uploads: koru_mcp_server::ImageUploads::new(),
        upload_server: Default::default(),
        engine: Engine {
            endpoint: koru_ipc::Endpoint::for_service_channel_root(
                "bots-write-unused",
                "internal-debug",
                std::path::Path::new("unused"),
            )
            .unwrap(),
            authority: caller.secret.clone(),
        },
        store: memory.client(),
        attachments: None,
        chats: None,
        folders: None,
        incarnation: Uuid::new_v4(),
    };
    let (resolver, secret, binding, _) = super::super::tests::fixture();
    let policy = serde_json::to_value(CapturedBotPolicy {
        workspace: b,
        destination: b,
        access: koru_delegate_core::BotAccess::Default,
        selected_pages: Default::default(),
        connections: Default::default(),
    })
    .unwrap();
    let configure = |reach| {
        let mut state = resolver.0.borrow_mut();
        let identity = state.as_mut().unwrap();
        identity.scope = owner.to_storage();
        identity.current_grant = policy.clone();
        identity.captured_grant = policy.clone();
        identity.task = Some(Task {
            workspace: a.as_uuid(),
            reach,
        });
    };
    let create = |target: Option<WorkspaceId>, revoke: bool| {
        let mut args =
            serde_json::json!({"title":"Synthetic result","operation_id":Uuid::new_v4()});
        if let Some(ws) = target {
            args["workspace_id"] = serde_json::json!(ws);
        }
        let call = Call::parse(
            Uuid::new_v4(),
            "create_document".into(),
            &serde_json::to_vec(&args).unwrap(),
        )
        .unwrap();
        let request = workspace::Request::new(secret.clone(), binding, &call).unwrap();
        let mut issued = record.clone();
        boundary.write_with(request, &resolver, |command| match command {
            Command::Record {
                prepared,
                operation,
                ..
            } => {
                assert_eq!(prepared.workspace, target.unwrap_or(a));
                issued.key.operation = operation;
                issued.store.workspace = prepared.workspace;
                issued.store.user_scope = owner;
                issued.store.request_key = operation;
                issued.store.document = DocumentId::new();
                issued.store.request_fingerprint = prepared.fingerprint;
                issued.prepared = prepared;
                Ok(Reply::Record(issued.clone()))
            }
            Command::Acquire {
                boundary, command, ..
            } => {
                issued.state = State::Leased;
                issued.lease = Some(Lease {
                    id: Uuid::new_v4(),
                    boundary,
                    acquire_command: command,
                    binding: issued.recorded_call,
                });
                if revoke {
                    memory
                        .with_store(move |store| store.move_workspace(a, other).unwrap())
                        .unwrap();
                }
                Ok(Reply::Admission(Admission::Execute(issued.clone())))
            }
            Command::Report { outcome, .. } => {
                issued.state = if matches!(&outcome, Outcome::Applied { .. }) {
                    State::Applied
                } else {
                    State::Refused
                };
                issued.outcome = Some(outcome);
                Ok(Reply::Record(issued.clone()))
            }
            Command::Get { .. } => Ok(Reply::Record(issued.clone())),
            _ => panic!("unexpected control"),
        })
    };
    configure(Reach::Workspace);
    let sources = workspace::Sources {
        scope: owner.to_storage(),
        grant: policy.clone(),
        role: None,
        knowledge: vec![],
        memory: None,
        launch: Some(Launch::Start {
            task: Some(Task {
                workspace: a.as_uuid(),
                reach: Reach::Workspace,
            }),
            resume: None,
        }),
        limit: Some("Scout".into()),
    };
    assert_eq!(
        boundary.limit_reason(&sources).unwrap().as_deref(),
        Some("This came from Scout and stays in Acme.")
    );
    let mut forged = sources;
    forged.memory = Some(Uuid::new_v4());
    assert_eq!(
        load_context(forged, |_, _| panic!("no home page read")).err(),
        Some(Error::NotAllowed)
    );
    assert_eq!(create(Some(b), false).err(), Some(Error::NotAllowed));
    assert_eq!(create(None, false).unwrap()["status"], "applied");
    configure(Reach::Profile);
    assert_eq!(create(Some(foreign), false).err(), Some(Error::NotAllowed));
    assert_eq!(create(Some(b), false).unwrap()["status"], "applied");
    assert_eq!(create(Some(b), true).unwrap()["status"], "refused");
    assert_eq!(create(Some(b), false).err(), Some(Error::NotAllowed));
    memory
        .with_store(move |s| {
            assert_eq!(s.documents(a).unwrap().len(), 1);
            assert_eq!(s.documents(b).unwrap().len(), 1);
            assert!(s.documents(foreign).unwrap().is_empty());
        })
        .unwrap();
}
