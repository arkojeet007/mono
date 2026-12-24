// SPDX-License-Identifier: MPL-2.0
//! Every delivery, including a retry, enters a real Door. Only the
//! process transport is replaced. The two owners and their stores are real.
use super::*;
mod matrix;
mod other;
mod tags;
use koru_bots_engine::{
    door::{Door, Port},
    messages::Publish,
    operations::fixture::Session,
};
use koru_core::{Kind, Node, NodeId, Parent, WorkspaceDoc};
use koru_store_core::{ProfileId, Timestamp, ports::HistoryReason};
use koru_store_server::memory::MemoryStore;
use serde_json::json;
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, PartialEq, Debug, Default)]
enum Stop {
    #[default]
    None,
    Record,
    Lease,
    Write,
    Report,
    Revoke,
    Hold,
}
struct Local {
    session: Arc<Mutex<Session>>,
    boundary: Boundary,
    stop: Mutex<Stop>,
    calls: Mutex<Vec<Uuid>>,
    held: Mutex<Option<(std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>)>>,
    home: WorkspaceId,
    other: ProfileId,
    page: DocumentId,
    ws: WorkspaceId,
}

impl Resolver for Local {
    fn catalog(&self, secret: &Secret) -> Result<(Value, bool), Error> {
        self.session
            .lock()
            .unwrap()
            .db
            .boundary_catalog_grant(secret)
    }
    fn resolve(&self, secret: &Secret, binding: Uuid, call: &Call) -> Result<Resolution, Error> {
        self.session
            .lock()
            .unwrap()
            .db
            .resolve_call(secret, binding, call)
    }
    fn resolve_bot_memory(
        &self,
        secret: &Secret,
        binding: Uuid,
        call: &Call,
        profile: Option<&ProfileWorkspaces>,
    ) -> Result<MemoryBinding, Error> {
        match self
            .session
            .lock()
            .unwrap()
            .memory(secret, binding, call, profile)?
        {
            worker::Reply::BotMemory {
                resolution,
                target_home,
                memory_page,
                seen_lists,
            } => Ok(MemoryBinding {
                resolution,
                target_home,
                page: memory_page,
                lists: seen_lists,
            }),
            _ => panic!(),
        }
    }
}

#[test]
fn inaccessible_retained_results_never_report_a_deletion_or_disclose_the_page() {
    for restart in [false, true] {
        for restore in [false, true] {
            let mut c = Case::new(restore);
            assert_eq!(c.run(Stop::None).unwrap()["status"], "applied");
            if restart {
                c.reopen();
            }
            c.memory
                .with_store(|s| s.move_workspace(c.local.ws, c.local.other).unwrap())
                .unwrap();
            assert_eq!(
                c.run(Stop::None).unwrap(),
                json!({"status":"applied","operation_id":c.operation,"presence":"could_not_check"})
            );
            if restore {
                c.request["arguments"]["entry_id"] = json!(Uuid::new_v4());
            } else {
                c.request["arguments"]["caption"] = "different".into();
            }
            assert_eq!(c.run(Stop::None).err(), Some(Error::OperationConflict));
            c.new_id();
            assert_eq!(c.run(Stop::None).err(), Some(Error::NotAllowed));
            assert!(
                c.local
                    .session
                    .lock()
                    .unwrap()
                    .operation(c.operation)
                    .is_none()
            );
            c.local.session.lock().unwrap().make_local();
            assert_eq!(c.run(Stop::None).err(), Some(Error::NotAllowed));
        }
    }
}

#[test]
fn new_ids_need_current_page_revisions_and_replays_keep_their_arguments() {
    for restore in [true, false] {
        for restart in [true, false] {
            let mut c = Case::new(restore);
            let answer = c.run(Stop::None).unwrap();
            assert_eq!(answer["status"], "applied");
            if restart {
                c.reopen();
            }
            let original = c.request.clone();
            if restore {
                c.request["arguments"]["entry_id"] = json!(Uuid::new_v4());
            } else {
                c.request["arguments"]["caption"] = json!("different");
            }
            assert_eq!(c.run(Stop::None).err(), Some(Error::OperationConflict));
            c.request = original;
            assert_eq!(c.run(Stop::None).unwrap(), answer);
            c.new_id();
            let stale = c.run(Stop::None).unwrap();
            assert_eq!(stale["status"], "refused");
            assert_eq!(stale["code"], "revision_conflict");
            assert_eq!(c.run(Stop::None).unwrap(), stale);
            assert_eq!(c.count(), 1);
            // Restore the other version so the second accepted request
            // definitely changes the page again.
            if restore {
                let entry = c
                    .memory
                    .with_store(|s| {
                        s.history_entries(c.local.ws, c.local.page, None, 16)
                            .unwrap()
                            .into_iter()
                            .find(|h| h.reason == HistoryReason::RestoreBefore)
                            .unwrap()
                            .id
                    })
                    .unwrap();
                c.request["arguments"]["entry_id"] = json!(entry);
            }
            c.new_id();
            c.request["arguments"]["base_revision"] = json!(revision(&c.snapshot()));
            let second = c.run(Stop::None).unwrap();
            assert_eq!(second["status"], "applied");
            let field = if restore { "label" } else { "node_id" };
            assert_ne!(answer[field], second[field]);
            assert_eq!(c.count(), 2);
            c.publish(2);
        }
    }
}

#[test]
fn deleted_block_before_and_after_confirmation_and_later_page_edit() {
    for restart in [false, true] {
        for confirmed in [false, true] {
            let mut c = Case::new(false);
            let answer = c.run(if confirmed { Stop::None } else { Stop::Write });
            let record = c.record();
            let mark = record.key.mark(PageEdit::AddImage);
            c.edit(|doc| doc.trash(NodeId::from_uuid(mark), 123, None).unwrap());
            assert_eq!(c.count(), 0);
            if restart {
                c.interrupt();
            }
            if confirmed {
                if restart {
                    c.reopen();
                }
                let mut expected = answer.unwrap();
                expected["present"] = false.into();
                assert_eq!(c.run(Stop::None).unwrap(), expected);
                assert_eq!(c.local.session.lock().unwrap().artifacts(), 1);
            } else {
                c.recover();
                c.acknowledge();
                assert_eq!(c.local.session.lock().unwrap().artifacts(), 0);
            }
            assert_eq!(c.count(), 0);
        }
        let mut c = Case::new(true);
        assert!(c.run(Stop::Write).is_err());
        c.edit(|doc| {
            doc.insert(Parent::Node(c.root), Node::task("After").unwrap())
                .unwrap();
        });
        let edited = c.snapshot().version();
        if restart {
            c.interrupt();
        }
        c.recover();
        if restart {
            c.reopen();
        }
        assert_eq!(c.run(Stop::None).unwrap()["status"], "applied");
        assert_eq!(c.snapshot().version(), edited);
        assert_eq!(c.count(), 1);
        c.publish(1);
    }
}

#[test]
fn before_marker_and_matching_state_cannot_prove_a_restore() {
    for restart in [false, true] {
        let mut c = Case::new(true);
        assert!(c.run(Stop::Lease).is_err());
        let mark = c.record().key.mark(PageEdit::Restore).to_string();
        let ws = c.local.ws;
        let page = c.local.page;
        let target = c
            .memory
            .with_store(|s| {
                let id = s.history_entries(ws, page, None, 5).unwrap()[0].id;
                s.capture_history(
                    ws,
                    page,
                    None,
                    HistoryReason::RestoreBefore,
                    Timestamp::now(),
                    Some(&mark),
                    None,
                    Some(&mark),
                )
                .unwrap();
                s.history_version(ws, id).unwrap().snapshot
            })
            .unwrap();
        c.edit(|doc| {
            doc.restore_snapshot_forward(&target).unwrap();
        });
        let version = c.snapshot().version();
        if restart {
            c.interrupt();
        }
        c.recover();
        c.acknowledge();
        assert_eq!(c.snapshot().version(), version);
        assert_eq!(c.count(), 0);
    }
}

#[test]
fn both_edits_require_current_authority_and_a_valid_scope_on_dispatch() {
    for restore in [false, true] {
        let c = Case::new(restore);
        let before = c.snapshot().version();
        let refused = c.run(Stop::Revoke).unwrap();
        assert_eq!(refused["status"], "refused");
        assert_eq!(c.record().state, State::Refused);
        assert_eq!(c.snapshot().version(), before);
        assert_eq!(c.count(), 0);
        let c = Case::new(restore);
        c.local.session.lock().unwrap().make_local();
        assert_eq!(c.run(Stop::None).err(), Some(Error::NotAllowed));
        assert_eq!(c.count(), 0);
    }
}
impl Port for Local {
    fn catalog(&self, secret: &Secret) -> Result<Vec<Value>, Error> {
        Ok(catalog(self, secret)?.as_array().unwrap().clone())
    }
    fn bind(&self, secret: &Secret, command: Uuid, call: &Call) -> Result<Binding, Error> {
        let mut ids = self.calls.lock().unwrap();
        assert!(!ids.contains(&call.door_call()));
        ids.push(call.door_call());
        let mut s = self.session.lock().unwrap();
        let worker = s.worker;
        s.db.bind_call(worker, secret, call, command, 4)
    }
    fn journal(&self, _: Binding, _: &str) -> Result<(), Error> {
        Ok(())
    }
    fn execute(&self, secret: &Secret, binding: Binding, call: &Call) -> Result<Value, Error> {
        let stop = std::mem::take(&mut *self.stop.lock().unwrap());
        let request = workspace::Request::new(secret.clone(), binding.id, call)?;
        match self
            .boundary
            .execute_with(request, self, |request| self.effect(call, request, stop))
        {
            workspace::Reply::Result(value) => Ok(value),
            workspace::Reply::Refused(error) => Err(error),
            _ => panic!(),
        }
    }
}

impl Local {
    fn effect(&self, call: &Call, request: workspace::Request, stop: Stop) -> Result<Value, Error> {
        if call.tool() == "create_image_upload" {
            return self.boundary.upload_with(request, self, |_, _| {
                Ok(("http://127.0.0.1:1".into(), Arc::new(Images)))
            });
        }
        if call.tool() == "create_bot" {
            let defaults = crate::bots_engine::mcp_creation::tests::directed_defaults();
            let revoke = RevokeOnDefaults {
                local: self,
                base: &defaults,
                revoke: stop == Stop::Revoke,
            };
            return self.boundary.create_bot_with(request, self, &revoke);
        }
        self.boundary.write_with(request, self, |command| {
            if stop == Stop::Write && matches!(&command, Command::Report { .. }) {
                return Err(Error::StorageUnavailable);
            }
            let cut = matches!(
                (stop, &command),
                (Stop::Record, Command::Record { .. })
                    | (Stop::Lease, Command::Acquire { .. })
                    | (Stop::Report, Command::Report { .. })
            );
            let reply =
                operations::control::handle(&mut self.session.lock().unwrap().db, command, 5);
            if let Reply::Refused(e) = reply {
                return Err(e);
            }
            if cut {
                return Err(Error::StorageUnavailable);
            }
            if stop == Stop::Hold && matches!(&reply, Reply::Admission(Admission::Execute(_))) {
                let (ready, release) = self.held.lock().unwrap().take().unwrap();
                ready.send(()).unwrap();
                release
                    .recv_timeout(std::time::Duration::from_secs(30))
                    .unwrap();
            }
            if stop == Stop::Revoke && matches!(&reply, Reply::Admission(Admission::Execute(_))) {
                let (ws, other) = (self.ws, self.other);
                self.boundary
                    .store
                    .with_store(move |s| s.move_workspace(ws, other).unwrap())
                    .unwrap();
            }
            Ok(reply)
        })
    }
}

struct RevokeOnDefaults<'a> {
    local: &'a Local,
    base: &'a dyn crate::bots_engine::mcp_creation::CreationDefaults,
    revoke: bool,
}

impl crate::bots_engine::mcp_creation::CreationDefaults for RevokeOnDefaults<'_> {
    fn resolve_default_agent(
        &self,
    ) -> Result<koru_ai_core::AiProviderId, koru_mcp_server::bot_service_wire::ServiceReply> {
        if self.revoke {
            let (ws, other) = (self.local.ws, self.local.other);
            self.local
                .boundary
                .store
                .with_store(move |s| s.move_workspace(ws, other).unwrap())
                .unwrap();
        }
        self.base.resolve_default_agent()
    }
    fn role_page_title(&self, profile: ProfileId) -> String {
        self.base.role_page_title(profile)
    }
}

struct Images;
impl koru_mcp_server::ImageBlobStore for Images {
    fn put_image(
        &self,
        _: &str,
        bytes: Vec<u8>,
        mime: &str,
        _: Option<&str>,
    ) -> Result<koru_store_core::model::Blob, koru_mcp_server::ToolError> {
        // MemoryStore has no file backend. Use the upload protocol's
        // content-addressed in-memory sink, with real PNG verification.
        Ok(koru_store_core::model::Blob {
            hash: koru_store_core::model::BlobHash::from_digest(
                "b3",
                &koru_store_core::checksum(&bytes),
            )
            .unwrap(),
            size: bytes.len() as u64,
            mime: mime.to_owned(),
            filename: None,
            created_at: Timestamp::now(),
            attributes: Default::default(),
        })
    }
}

struct Case {
    local: Arc<Local>,
    door: Arc<Door>,
    turn: Turn,
    memory: MemoryStore,
    operation: Uuid,
    request: Value,
    root: NodeId,
    restore: bool,
}
impl Case {
    fn new(restore: bool) -> Self {
        Self::target(restore, false)
    }
    fn target(restore: bool, at_home: bool) -> Self {
        Self::with_access(restore, at_home, koru_delegate_core::BotAccess::Workspace)
    }
    fn with_access(restore: bool, at_home: bool, access: koru_delegate_core::BotAccess) -> Self {
        use base64::Engine as _;
        let memory = MemoryStore::open("profile-page-edits").unwrap();
        let now = Timestamp::now();
        let (owner, profile, home, ws, other, page) = memory
            .with_store(|s| {
                let owner = s.local_user_scope().unwrap();
                let profile = s
                    .create_profile("One", None, None, Default::default(), now)
                    .unwrap()
                    .id;
                let other = s
                    .create_profile("Other", None, None, Default::default(), now)
                    .unwrap()
                    .id;
                let home = s.create_workspace(profile, "Home", now).unwrap().id;
                let ws = if at_home {
                    home
                } else {
                    s.create_workspace(profile, "Other workspace", now)
                        .unwrap()
                        .id
                };
                let (page, _) = s
                    .create_document(ws, "Page", "page", None, None, now)
                    .unwrap();
                (owner, profile, home, ws, other, page)
            })
            .unwrap();
        let mut doc =
            WorkspaceDoc::create(koru_core::WorkspaceId::from_uuid(ws.as_uuid()), "Page").unwrap();
        let root = doc
            .insert(Parent::Root, Node::document("Page").unwrap())
            .unwrap();
        memory
            .client()
            .apply_document_update(ws, page, doc.export_snapshot().unwrap(), now)
            .unwrap()
            .unwrap();
        let target = memory
            .with_store(|s| {
                s.capture_history(
                    ws,
                    page,
                    None,
                    HistoryReason::McpAfter,
                    now,
                    None,
                    None,
                    None,
                )
                .unwrap()
            })
            .unwrap();
        let before = doc.version();
        doc.insert(Parent::Node(root), Node::task("Later").unwrap())
            .unwrap();
        memory
            .client()
            .apply_document_update(ws, page, doc.export_updates_since(&before).unwrap(), now)
            .unwrap()
            .unwrap();
        let mut session = Session::new(
            owner.to_storage(),
            home,
            ProfileWorkspaces {
                workspace: home.as_uuid(),
                profile: profile.as_uuid(),
                homes: if at_home {
                    vec![home.as_uuid()]
                } else {
                    vec![home.as_uuid(), ws.as_uuid()]
                },
            },
            access,
        );
        let (secret, turn) = session.launch();
        let operation = Uuid::new_v4();
        let key = Key {
            scope: owner.to_storage(),
            bot: session.worker.bot,
            thread: session.thread,
            operation,
        };
        let boundary = Boundary {
            attachments: None,
            state: std::sync::Weak::new(),
            chats: Some(Arc::new(matrix::Chats(profile))),
            uploads: koru_mcp_server::ImageUploads::new(),
            upload_server: Default::default(),
            engine: Engine {
                endpoint: koru_ipc::Endpoint::for_service_channel_root(
                    "profile-unused",
                    "internal-debug",
                    std::path::Path::new("unused"),
                )
                .unwrap(),
                authority: secret.clone(),
            },
            store: memory.client(),
            folders: Some(Arc::new(matrix::Disk::attached_to(home))),
            incarnation: Uuid::new_v4(),
        };
        let mut args = json!({"workspace_id":ws,"document_id":page,"operation_id":operation,"base_revision":revision(&doc)});
        let name = if restore {
            args["entry_id"] = json!(target.id);
            "restore_document_version"
        } else {
            let grant = boundary
                .uploads
                .create(upload_scope(&key, ws), None, now.millis())
                .unwrap();
            let png=base64::engine::general_purpose::STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=").unwrap();
            boundary
                .uploads
                .complete(&grant.upload_id, &grant.token, &png, now.millis(), &Images)
                .unwrap();
            args["upload_id"] = json!(grant.upload_id);
            args["parent_id"] = json!(root.to_storage());
            "add_image"
        };
        let session = Arc::new(Mutex::new(session));
        let mut boundary = boundary;
        boundary.attachments = Some(Arc::new(
            crate::bots_engine::mcp_creation::tests::directed_gateway(
                session.clone(),
                owner,
                ws,
                profile,
            ),
        ));
        let local = Arc::new(Local {
            held: Mutex::new(None),
            session,
            boundary,
            stop: Mutex::new(Stop::None),
            calls: Mutex::new(vec![]),
            other,
            home,
            page,
            ws,
        });
        let door = Arc::new(Door::open(secret, local.clone()).unwrap());
        Self {
            local,
            door,
            turn,
            memory,
            operation,
            request: json!({"name":name,"arguments":args}),
            root,
            restore,
        }
    }
    fn run(&self, stop: Stop) -> Result<Value, Error> {
        *self.local.stop.lock().unwrap() = stop;
        self.door.call(&serde_json::to_vec(&self.request).unwrap())
    }
    fn record(&self) -> Record {
        self.local
            .session
            .lock()
            .unwrap()
            .operation(self.operation)
            .unwrap()
    }
    fn snapshot(&self) -> WorkspaceDoc {
        WorkspaceDoc::from_snapshot(
            &self
                .memory
                .with_store(|s| s.snapshot(self.local.ws, self.local.page).unwrap())
                .unwrap(),
        )
        .unwrap()
    }
    fn count(&self) -> usize {
        match self.request["name"].as_str().unwrap() {
            "replace_image" | "save_document_version" => {
                let replace = self.request["name"] == "replace_image";
                return self
                    .memory
                    .with_store(|s| {
                        s.history_entries(self.local.ws, self.local.page, None, 64)
                            .unwrap()
                            .iter()
                            .filter(|e| {
                                if replace {
                                    e.reason == HistoryReason::McpAfter
                                } else {
                                    e.reason == HistoryReason::Manual
                                }
                            })
                            .count()
                    })
                    .unwrap()
                    - usize::from(replace);
            }
            "ensure_file_note" => {
                return self
                    .memory
                    .with_store(|s| {
                        s.documents(self.local.ws)
                            .unwrap()
                            .iter()
                            .filter(|entry| entry.kind == "note")
                            .count()
                    })
                    .unwrap();
            }
            _ => {}
        }
        if self.restore {
            self.memory
                .with_store(|s| {
                    s.history_entries(self.local.ws, self.local.page, None, 64)
                        .unwrap()
                        .iter()
                        .filter(|h| h.reason == HistoryReason::RestoreAfter)
                        .count()
                })
                .unwrap()
        } else {
            let doc = self.snapshot();
            doc.children(Parent::Node(self.root))
                .unwrap()
                .into_iter()
                .filter(|&id| doc.kind_of(id) == Some(Kind::Image))
                .count()
        }
    }
    fn edit(&self, apply: impl FnOnce(&mut WorkspaceDoc)) {
        let mut doc = self.snapshot();
        let before = doc.version();
        apply(&mut doc);
        self.memory
            .client()
            .apply_document_update(
                self.local.ws,
                self.local.page,
                doc.export_updates_since(&before).unwrap(),
                Timestamp::now(),
            )
            .unwrap()
            .unwrap();
    }
    fn recover(&self) {
        let record = self.record();
        let boundary = &self.local.boundary;
        use workspace::{RecoveryReply::*, RecoveryRequest::*};
        let Drained(drain) = boundary
            .recover(Fence {
                record: record.clone(),
                force: true,
            })
            .unwrap()
        else {
            panic!()
        };
        let mut s = self.local.session.lock().unwrap();
        let record = s.db.record_operation_drain(&record.key, drain).unwrap();
        let Evidence(verified) = boundary
            .recover(Lookup {
                record: record.clone(),
            })
            .unwrap()
        else {
            panic!()
        };
        s.db.reconcile_operation(&record.key, verified).unwrap();
    }
    fn interrupt(&self) {
        self.local
            .session
            .lock()
            .unwrap()
            .db
            .recover_interrupted_turns()
            .unwrap();
    }
    fn reopen(&mut self) {
        let (secret, turn) = {
            let mut s = self.local.session.lock().unwrap();
            s.db.recover_interrupted_turns().unwrap();
            s.launch()
        };
        self.turn = turn;
        self.door = Arc::new(Door::open(secret, self.local.clone()).unwrap());
    }
    fn acknowledge(&mut self) {
        let record = self.record();
        assert_eq!(record.state, State::Unresolved);
        {
            let mut s = self.local.session.lock().unwrap();
            assert!(s.waiting());
            assert_eq!(s.artifacts(), 0);
            let Session {
                ref mut db,
                ref person,
                thread,
                ..
            } = *s;
            db.continue_operations(person, Uuid::new_v4(), thread, &[record.key], 10)
                .unwrap();
        }
        self.reopen();
        assert_eq!(self.run(Stop::None).unwrap()["status"], "unresolved");
    }
    fn new_id(&mut self) {
        self.operation = Uuid::new_v4();
        self.request["arguments"]["operation_id"] = json!(self.operation);
    }
    fn publish(&self, count: usize) {
        let mut s = self.local.session.lock().unwrap();
        assert_eq!(s.artifacts(), usize::from(count > 0));
        assert_eq!(
            s.notes()
                .iter()
                .filter(|n| n["notice"] == "operation_applied")
                .count(),
            count
        );
        let published =
            s.db.publish_reply(
                &Publish {
                    command: Uuid::new_v4(),
                    turn: self.turn,
                    body: "Done".into(),
                    outputs: vec![],
                    stats: None,
                },
                11,
            )
            .unwrap();
        assert_eq!(s.published(published.answer.message), count);
    }
}

fn revision(doc: &WorkspaceDoc) -> String {
    doc.version()
        .encode()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[test]
fn four_stops_retry_via_new_calls_and_new_sessions() {
    for restore in [false, true] {
        for restart in [false, true] {
            for stop in [Stop::Record, Stop::Lease, Stop::Write, Stop::Report] {
                let mut c = Case::new(restore);
                assert_eq!(
                    c.run(stop).err(),
                    Some(Error::StorageUnavailable),
                    "{restore} {restart} {stop:?}"
                );
                let after = c.record();
                assert_eq!(
                    after.state,
                    match stop {
                        Stop::Record => State::Recorded,
                        Stop::Report => State::Applied,
                        _ => State::Leased,
                    }
                );
                assert_eq!(
                    c.count(),
                    usize::from(matches!(stop, Stop::Write | Stop::Report))
                );
                if matches!(stop, Stop::Lease | Stop::Write) {
                    assert_eq!(c.run(Stop::None).unwrap()["status"], "pending");
                    if restart {
                        c.interrupt();
                    }
                    c.recover();
                }
                if restart && stop != Stop::Lease {
                    c.reopen();
                }
                if stop == Stop::Lease {
                    c.acknowledge();
                    assert_eq!(c.count(), 0);
                    c.new_id();
                }
                let first = c.run(Stop::None).unwrap();
                assert_eq!(first["status"], "applied");
                let key = &c.record().key;
                let (field, kind, other) = if restore {
                    ("label", PageEdit::Restore, PageEdit::AddImage)
                } else {
                    ("node_id", PageEdit::AddImage, PageEdit::Restore)
                };
                assert_eq!(first[field], json!(key.mark(kind)));
                assert_ne!(first[field], json!(key.mark(other)));
                for foreign in [
                    Key {
                        scope: Uuid::new_v4().to_string(),
                        ..key.clone()
                    },
                    Key {
                        thread: Uuid::new_v4(),
                        ..key.clone()
                    },
                    Key {
                        bot: Uuid::new_v4(),
                        ..key.clone()
                    },
                ] {
                    assert_ne!(first[field], json!(foreign.mark(kind)));
                }
                assert_eq!(c.record().state, State::Applied);
                if let Some(Outcome::Applied { result, .. }) = after.outcome {
                    assert_eq!(result, first);
                }
                assert_eq!(c.run(Stop::None).unwrap(), first);
                assert_eq!(c.count(), 1);
                c.publish(1);
            }
        }
    }
}
#[test]
fn one_lease_even_when_a_slow_first_call_returns_after_a_retry() {
    use std::sync::mpsc::channel;
    for tool in [
        "add_image",
        "restore_document_version",
        "save_document_version",
        "replace_image",
        "ensure_file_note",
    ] {
        for restart in [true, false] {
            let mut c = Case::named(tool);
            let (started, ready) = channel();
            let (release, wait) = channel();
            *c.local.held.lock().unwrap() = Some((started, wait));
            *c.local.stop.lock().unwrap() = Stop::Hold;
            let door = c.door.clone();
            let bytes = serde_json::to_vec(&c.request).unwrap();
            let thread = std::thread::spawn(move || door.call(&bytes));
            ready
                .recv_timeout(std::time::Duration::from_secs(30))
                .unwrap();
            assert_eq!(c.run(Stop::None).unwrap()["status"], "pending");
            if restart {
                c.interrupt();
            }
            assert_eq!(c.count(), 0);
            release.send(()).unwrap();
            let first = thread.join().unwrap();
            if restart {
                assert_eq!(first.err(), Some(Error::CredentialRevoked));
                c.reopen();
            } else {
                assert_eq!(first.unwrap()["status"], "applied");
            }
            assert_eq!(c.run(Stop::None).unwrap()["status"], "applied");
            assert_eq!(c.count(), 1);
            c.publish(1);
        }
    }
}

#[test]
fn creation_fails_closed_when_the_gateway_has_gone_away() {
    let c = Case::new(true);
    let boundary = &c.local.boundary;
    let call = Call::parse(Uuid::new_v4(), "create_bot".into(), b"{}").unwrap();
    let request =
        workspace::Request::new(boundary.engine.authority.clone(), Uuid::new_v4(), &call).unwrap();
    assert_eq!(
        boundary.create_bot(request).err(),
        Some(Error::EngineUnavailable)
    );
}

#[test]
fn creation_names_only_its_maker_and_replays_a_deleted_bot() {
    use koru_bots_engine::person;
    for restart in [true, false] {
        let mut c = Case::new(true);
        c.request = json!({"name":"create_bot","arguments":{"workspace_id":c.local.ws,"name":"Scout","idempotency_key":c.operation}});
        let answer = c.run(Stop::None).unwrap();
        assert_eq!(answer["stage"], "completed");
        let bot = Uuid::parse_str(answer["bot_id"].as_str().unwrap()).unwrap();
        if restart {
            c.reopen();
        }
        assert_eq!(c.run(Stop::None).unwrap(), answer);
        c.request["arguments"]["name"] = "Someone else".into();
        assert_eq!(c.run(Stop::None).err(), Some(Error::Conflict));
        c.request["arguments"]["name"] = "Scout".into();
        {
            let mut s = c.local.session.lock().unwrap();
            let mut person = |command| {
                let request = person::Request {
                    owner: s.person.owner.clone(),
                    sender: s.person.sender.clone(),
                    profile: None,
                    command,
                };
                person::handle(
                    &mut s.db,
                    &Default::default(),
                    &mut Default::default(),
                    request,
                    10,
                )
                .unwrap()
                .0
            };
            let revision = person(person::Command::Read {
                query: person::Query::Bot { bot },
            })["revision"]
                .as_u64()
                .unwrap();
            person(person::Command::Change {
                id: Uuid::new_v4(),
                action: person::Change::BotLifecycle {
                    bot,
                    revision,
                    lifecycle: person::Lifecycle::Trashed,
                    source: None,
                },
            });
            person(person::Command::PurgeBot {
                id: Uuid::new_v4(),
                bot,
            });
        }
        if restart {
            c.reopen();
        }
        assert_eq!(c.run(Stop::None).unwrap(), answer);
        let s = c.local.session.lock().unwrap();
        let notes = s.notes();
        assert_eq!(s.artifacts(), 0);
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0]["notice"], "bot_created");
        assert_eq!(notes[0]["maker"], json!(s.worker.bot));
        assert_eq!(notes[0]["maker_name"], "Maker");
        assert_eq!(notes[0]["bot"], json!(bot));
    }

    let mut c = Case::new(true);
    c.request = json!({"name":"create_bot","arguments":{"workspace_id":c.local.ws,"name":"Scout","idempotency_key":c.operation}});
    assert_eq!(c.run(Stop::Revoke).err(), Some(Error::NotAllowed));
    let s = c.local.session.lock().unwrap();
    assert_eq!(s.artifacts(), 0);
    assert!(s.notes().is_empty());
}

#[test]
fn global_access_keeps_the_persons_page_protected_until_all_pages_is_selected() {
    use koru_delegate_core::BotAccess;
    for (access, may_edit) in [(BotAccess::Default, false), (BotAccess::Workspace, true)] {
        let mut c = Case::with_access(false, false, access);
        assert_ne!(c.local.home, c.local.ws);
        let before = revision(&c.snapshot());
        c.request = json!({"name":"edit_document","arguments":{"workspace_id":c.local.ws,"document_id":c.local.page,
            "operation_id":c.operation,"base_revision":before,"operations":[
            {"op":"insert","kind":"paragraph","parent_id":c.root.to_storage(),"text":"Changed by global Bot"}]}});
        if may_edit {
            assert_eq!(c.run(Stop::None).unwrap()["status"], "applied");
            assert_ne!(revision(&c.snapshot()), before);
        } else {
            assert_eq!(c.run(Stop::None).err(), Some(Error::NotAllowed));
            assert_eq!(revision(&c.snapshot()), before);
        }
        c.new_id();
        c.request = json!({"name":"create_document","arguments":{"workspace_id":c.local.ws,"operation_id":c.operation,"title":"Created by global Bot"}});
        let result = c.run(Stop::None).unwrap();
        assert_eq!(result["status"], "applied", "{result}");
        assert_eq!(c.run(Stop::None).unwrap(), result);
    }
}
