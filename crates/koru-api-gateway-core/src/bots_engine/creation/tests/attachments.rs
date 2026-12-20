// SPDX-License-Identifier: MPL-2.0
use super::*;
mod artifacts;
use crate::bots_engine::attachments::Operation;
use koru_ai_core::{AttachmentSource, ChatAttachmentId, ChatId, StoreContextPort};
use koru_ai_wire::bot_threads::{Command as C, Response as R};
struct Context;
impl StoreContextPort for Context {
    fn resolve_document(
        &self,
        _: DocumentId,
        _: Option<ProfileId>,
    ) -> Result<koru_ai_core::DocumentContext, koru_ai_core::AiError> {
        panic!("no document read")
    }
    fn create_document(
        &self,
        _: Uuid,
        _: &koru_ai_core::DocumentDestination,
        _: &str,
    ) -> Result<DocumentId, koru_ai_core::AiError> {
        panic!("no document write")
    }
    fn read_workspace_file(
        &self,
        _: WorkspaceId,
        _: DocumentId,
        _: ProfileId,
    ) -> Result<koru_ai_core::WorkspaceFileData, koru_ai_core::AiError> {
        Ok(koru_ai_core::WorkspaceFileData {
            file_name: "fixture.txt".into(),
            bytes: b"synthetic".to_vec(),
        })
    }
}
fn principal() -> crate::GatewayPrincipal {
    crate::GatewayPrincipal {
        label: "synthetic".into(),
        scopes: vec![koru_ai_api::AiScope::ManageBots.as_str().into()],
    }
}
fn upload(id: ChatAttachmentId) -> Operation {
    Operation::Upload {
        id,
        name: "fixture.txt".into(),
        source: AttachmentSource::Drop,
        bytes: bytes::Bytes::from_static(b"synthetic"),
    }
}
fn run(
    f: &Fixture,
    chat: ChatId,
    op: Operation,
) -> Result<Option<axum::response::Response>, Error> {
    f.gateway
        .attachment_operation(&principal(), chat, op, &Context)
}
#[test]
fn upload_retry_remove_and_engine_refusal_never_fall_through_to_legacy() {
    let f = Fixture::new();
    let bot = creation(f.gateway.window_command(form(&f)).unwrap())
        .bot
        .unwrap();
    let id = ChatAttachmentId::new();
    assert!(run(&f, ChatId::new(), upload(id)).unwrap().is_none());
    assert!(run(&f, bot.main_chat, upload(id)).unwrap().is_some());
    assert!(run(&f, bot.main_chat, upload(id)).unwrap().is_some());
    assert!(
        run(
            &f,
            bot.main_chat,
            Operation::Read {
                id,
                thumbnail: false
            }
        )
        .unwrap()
        .is_some()
    );
    assert!(
        run(&f, bot.main_chat, Operation::Remove(id))
            .unwrap()
            .is_some()
    );
    assert_eq!(
        run(&f, bot.main_chat, upload(id)).unwrap_err(),
        Error::NotAllowed
    );
    assert_eq!(
        run(
            &f,
            bot.main_chat,
            Operation::Read {
                id,
                thumbnail: false
            }
        )
        .unwrap_err(),
        Error::NotAllowed
    );
    f.store.moved.store(true, Ordering::Relaxed);
    assert_eq!(
        run(&f, bot.main_chat, upload(ChatAttachmentId::new())).unwrap_err(),
        Error::NotAllowed
    );
}
#[test]
fn path_reference_does_not_read_disk_and_requires_first_party_scope() {
    let f = Fixture::new();
    let bot = creation(f.gateway.window_command(form(&f)).unwrap())
        .bot
        .unwrap();
    let id = ChatAttachmentId::new();
    let request = koru_ai_wire::ReferenceAttachmentRequest {
        id,
        kind: koru_ai_core::AttachmentKind::Folder,
        path: if cfg!(windows) {
            r"C:\fixture\source"
        } else {
            "/fixture/source"
        }
        .into(),
    };
    assert!(
        run(&f, bot.main_chat, Operation::Reference(request.clone()))
            .unwrap()
            .is_some()
    );
    assert_eq!(
        run(
            &f,
            bot.main_chat,
            Operation::Read {
                id,
                thumbnail: false
            }
        )
        .unwrap_err(),
        Error::NotAllowed
    );
    let mut no_scope = principal();
    no_scope.scopes.clear();
    assert_eq!(
        f.gateway
            .attachment_operation(
                &no_scope,
                bot.main_chat,
                upload(ChatAttachmentId::new()),
                &Context
            )
            .unwrap_err(),
        Error::NotAllowed
    );
    let mut invalid = request;
    invalid.path = "relative/path".into();
    assert_eq!(
        run(&f, bot.main_chat, Operation::Reference(invalid)).unwrap_err(),
        Error::InvalidRequest
    );
}
#[test]
fn workspace_copy_rechecks_scope_before_reading_bytes() {
    let f = Fixture::new();
    let bot = creation(f.gateway.window_command(form(&f)).unwrap())
        .bot
        .unwrap();
    let request = koru_ai_wire::FromWorkspaceAttachmentRequest {
        id: ChatAttachmentId::new(),
        workspace: f.store.home,
        document: DocumentId::new(),
    };
    assert!(
        run(&f, bot.main_chat, Operation::Workspace(request.clone()))
            .unwrap()
            .is_some()
    );
    let mut forbidden = request;
    forbidden.id = ChatAttachmentId::new();
    forbidden.workspace = WorkspaceId::new();
    assert_eq!(
        run(&f, bot.main_chat, Operation::Workspace(forbidden)).unwrap_err(),
        Error::NotAllowed
    );
}

#[test]
fn room_thread_actions_require_management_and_confirm_the_current_member_set() {
    use crate::bots_engine::window::readiness::Refusal;
    use koru_ai_core::bots::BotCommand;
    use koru_ai_wire::bot_threads::EntityOrigin;
    let f = Fixture::new();
    let create = |name: &str| {
        let mut command = form(&f);
        if let BotCommand::CreateBotWithRole { config, .. } = &mut command {
            config.name = name.into();
        }
        creation(f.gateway.window_command(command).unwrap())
            .bot
            .unwrap()
            .id
    };
    let (a, b, c) = (create("First"), create("Second"), create("Third"));
    let call = |cmd: C| {
        let encoded = serde_json::to_vec(&cmd).unwrap();
        f.gateway.thread_command(
            &principal(),
            serde_json::from_slice(&encoded).unwrap(),
            |_| Ok(()),
        )
    };
    let Ok(R::Accepted { thread, .. }) = call(C::Assign {
        id: Uuid::new_v4(),
        thread: None,
        assignees: vec![a, b],
        mentions: vec![b],
        entity: EntityOrigin {
            workspace_id: f.store.home.as_uuid(),
            document_id: Uuid::new_v4(),
            node_id: None,
            entity_kind: "document".into(),
            title_snapshot: "Plan".into(),
            excerpt_snapshot: String::new(),
        },
        instructions: "Review".into(),
        attachments: vec![],
        supplied_context: vec![],
    }) else {
        panic!("Room assignment")
    };
    let thread = ChatId::from_uuid(thread);
    let add = C::AddParticipant {
        id: Uuid::new_v4(),
        thread,
        bot: c,
    };
    let mut denied = principal();
    denied.scopes.clear();
    assert!(matches!(
        f.gateway.thread_command(&denied, add.clone(), |_| Ok(())),
        Err(Refusal::Engine(Error::NotAllowed))
    ));
    let send = || C::Send {
        workspace: None,
        from_card: None,
        id: Uuid::new_v4(),
        bot: a,
        thread,
        mentions: vec![c],
        body: "Review".into(),
        in_reply_to: None,
        attachments: vec![],
        references: vec![],
    };
    assert!(matches!(
        call(send()),
        Err(Refusal::Engine(Error::NotAllowed))
    ));
    assert!(matches!(
        call(add.clone()),
        Ok(R::Changed {
            replayed: false,
            ..
        })
    ));
    assert!(matches!(call(add), Ok(R::Changed { replayed: true, .. })));
    assert!(matches!(call(send()), Ok(R::Accepted { .. })));
    assert!(matches!(
        call(C::SetRoomLead {
            id: Uuid::new_v4(),
            thread,
            bot: c
        }),
        Ok(R::Changed { .. })
    ));
    let Ok(R::Read { snapshot }) = call(C::Read { thread }) else {
        panic!("Room read")
    };
    assert_eq!(snapshot.room.unwrap().lead_bot, Some(c.as_uuid()));
    let target = Uuid::new_v4();
    for action in [
        C::ContinueRoom {
            id: Uuid::new_v4(),
            thread,
            target,
        },
        C::StopRoom {
            id: Uuid::new_v4(),
            thread,
            target,
        },
    ] {
        assert!(matches!(
            call(action),
            Err(Refusal::Engine(Error::StaleTurn))
        ));
    }
}

#[test]
fn assignment_stages_through_shared_upload_and_retries_without_revalidating_bound_files() {
    use base64::Engine as _;
    use koru_ai_wire::bot_threads::{EntityOrigin, ReferenceTarget, SuppliedContextRef};
    let f = Fixture::new();
    let bot = creation(f.gateway.window_command(form(&f)).unwrap())
        .bot
        .unwrap();
    // Use the desktop command/response JSON shape on both sides of the
    // authenticated gateway adapter. All transports and files stay in memory.
    let call = |command: C| {
        let command = serde_json::from_slice(&serde_json::to_vec(&command).unwrap()).unwrap();
        f.gateway
            .thread_command(&principal(), command, |_| Ok(()))
            .map(|response| {
                serde_json::from_slice::<R>(&serde_json::to_vec(&response).unwrap()).unwrap()
            })
    };
    let entity = EntityOrigin {
        entity_kind: "task".into(),
        workspace_id: f.store.home.as_uuid(),
        document_id: Uuid::new_v4(),
        node_id: Some(Uuid::new_v4()),
        title_snapshot: "Task list".into(),
        excerpt_snapshot: "Research".into(),
    };
    let reserve = |id| {
        let Ok(R::PreparedAssignment { thread }) = call(C::PrepareAssignment {
            id,
            assignees: vec![bot.id],
            entity: entity.clone(),
        }) else {
            panic!("reservation failed")
        };
        thread
    };
    let abandoned = reserve(Uuid::new_v4());
    run(&f, abandoned, upload(ChatAttachmentId::new()))
        .unwrap()
        .unwrap();
    assert!(matches!(
        call(C::CancelPreparedAssignment { thread: abandoned }),
        Ok(R::CancelledPreparedAssignment { .. })
    ));
    assert!(
        run(&f, abandoned, upload(ChatAttachmentId::new()))
            .unwrap()
            .is_none()
    );
    let id = Uuid::new_v4();
    let thread = reserve(id);
    assert!(call(C::Read { thread }).is_err());
    let file = ChatAttachmentId::new();
    run(&f, thread, upload(file)).unwrap().unwrap();
    let image = ChatAttachmentId::new();
    let png=base64::engine::general_purpose::STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=").unwrap();
    assert!(
        run(
            &f,
            thread,
            Operation::Upload {
                id: image,
                name: "sample.png".into(),
                source: AttachmentSource::Drop,
                bytes: png.clone().into()
            }
        )
        .unwrap()
        .unwrap()
        .status()
        .is_success()
    );
    let command = |workspace_id| C::Assign {
        id,
        thread: Some(thread),
        assignees: vec![bot.id],
        mentions: Vec::new(),
        entity: entity.clone(),
        instructions: String::new(),
        supplied_context: vec![SuppliedContextRef {
            workspace_id,
            document_id: entity.document_id,
            title: "Task list".into(),
        }],
        attachments: vec![file.as_uuid(), image.as_uuid()],
    };
    let Err(error) = call(command(Uuid::new_v4())) else {
        panic!("foreign context accepted")
    };
    assert_eq!(
        error.response(false).status(),
        axum::http::StatusCode::FORBIDDEN
    );
    let Ok(R::Accepted {
        thread: actual,
        message,
        replayed: false,
        ..
    }) = call(command(entity.workspace_id))
    else {
        panic!("assign failed")
    };
    assert_eq!(actual, thread.as_uuid());
    let Ok(R::Read { snapshot }) = call(C::Read { thread }) else {
        panic!("assigned thread not readable")
    };
    assert_eq!(snapshot.conversation.chat.title, entity.title_snapshot);
    assert!(
        matches!(call(command(entity.workspace_id)),Ok(R::Accepted{message:same,replayed:true,..}) if same==message)
    );
    let Ok(R::History { messages, .. }) = call(C::History {
        thread,
        before: None,
    }) else {
        panic!("history failed")
    };
    assert_eq!(messages.len(), 1);
    let attachment: koru_ai_core::ChatAttachment =
        serde_json::from_value(messages[0].content.attachments[0].clone()).unwrap();
    assert_eq!(attachment.id, file);
    assert_eq!(attachment.message_id.unwrap().as_uuid(), message);
    let scope = f.store.owner.user_scope.to_storage();
    let who = koru_bots_engine::messages::Person {
        sender: format!("person:{scope}"),
        owner: scope.clone(),
    };
    let mut state = f.engine.lock().unwrap();
    let db = &mut state.0;
    let take = |db: &mut koru_bots_engine::Database| {
        db.claim_messages(
            bot.id.as_uuid(),
            actual,
            Uuid::new_v4(),
            Uuid::new_v4(),
            koru_bots_engine::messages::Resume::Rebuilt,
            256 * 1024,
            5,
        )
        .unwrap()
    };
    let delivery = take(db).unwrap();
    assert_eq!(delivery.work.len(), 1);
    assert_eq!(delivery.work[0].id, message);
    // The authenticated grant is separately exercised by the engine's
    // assignment lifecycle test. Pass its exact retained records to the real
    // gateway path resolver over the memory-only file authority.
    let files = [file, image]
        .into_iter()
        .map(|id| {
            db.read_attachment(&who, actual, id.as_uuid())
                .unwrap()
                .unwrap()
        })
        .collect();
    let grant = koru_bots_engine::authority::input::Grant {
        resolution: koru_bots_engine::authority::Resolution {
            task: None,
            scope,
            bot: bot.id.as_uuid(),
            thread: actual,
            binding: koru_bots_engine::authority::Binding {
                id: Uuid::new_v4(),
                turn: delivery.turn,
            },
            captured_grant: serde_json::Value::Null,
            current_grant: serde_json::Value::Null,
        },
        delivery,
        files,
    };
    let prepared = f.gateway.input_files(&grant).unwrap();
    prepared.validate(&grant.delivery).unwrap();
    assert_eq!(prepared.files.len(), 2);
    for (resource, (id, bytes)) in prepared
        .files
        .iter()
        .zip([(file, b"synthetic".as_slice()), (image, png.as_slice())])
    {
        assert_eq!(resource.id, id.as_uuid());
        assert_eq!(
            f.gateway
                .files
                .read(Path::new(&resource.path), bytes.len())
                .unwrap(),
            bytes
        );
        assert_eq!(resource.image.is_some(), id == image);
    }
    db.delivery_accepted(grant.delivery.turn, grant.delivery.id)
        .unwrap();
    let published = db
        .publish_reply(
            &koru_bots_engine::messages::Publish {
                command: Uuid::new_v4(),
                turn: grant.delivery.turn,
                body: "Read both files".into(),
                outputs: vec![],
                stats: None,
            },
            6,
        )
        .unwrap()
        .answer;
    assert_eq!(published.answered, 1);
    assert!(take(db).is_none());
    drop(state);
    assert!(
        matches!(call(command(entity.workspace_id)),Ok(R::Accepted{message:same,replayed:true,..}) if same==message)
    );
    assert!(take(&mut f.engine.lock().unwrap().0).is_none());
    let Ok(R::History { messages, .. }) = call(C::History {
        thread: bot.main_chat,
        before: None,
    }) else {
        panic!("main chat history")
    };
    let pointers: Vec<_> = messages
        .iter()
        .filter(|m| {
            m.content
                .references
                .first()
                .is_some_and(|p| p["thread"] == serde_json::json!(actual))
        })
        .collect();
    assert_eq!(pointers.len(), 1);
    assert_eq!(pointers[0].content.references[0]["ref_kind"], "assignment");
    let Ok(R::AssignmentOrigins { items, next: None }) = call(C::AssignmentOrigins {
        workspace_id: entity.workspace_id,
        document_id: entity.document_id,
        after: None,
    }) else {
        panic!("origins failed")
    };
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].thread, actual);
    let Ok(R::ReferenceSummaries {
        items,
        stamp: Some(stamp),
    }) = call(C::ReferenceSummaries {
        include_global: false,
        workspace: Some(f.store.home),
        targets: vec![ReferenceTarget::Conversation { thread }],
    })
    else {
        panic!("summaries failed")
    };
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].origin.as_ref().unwrap().node_id, entity.node_id);
    assert_eq!(items[0].reply, Some(published.message));
    let newest = items[0].newest_reply.unwrap();
    assert_eq!(newest.id, published.message);
    assert!(newest.position > 0);
    use koru_ai_core::bots::{BotCommand, BotResponse, threads as model};
    let Ok(R::Threads { page }) = call(C::Threads(model::Threads {
        include_global: false,
        workspace: f.store.home,
        tab: model::Tab::All,
        search: String::new(),
        cursor: None,
    })) else {
        panic!("thread listing")
    };
    let row = page.items.iter().find(|r| r.thread == actual).unwrap();
    assert_eq!(row.page_name.as_deref(), Some("Current title"));
    assert_eq!(row.newest_reply, Some(newest));
    assert_eq!(page.stamp, stamp);
    f.store.deleted.store(true, Ordering::Relaxed);
    let BotResponse::Chats { page } = f
        .gateway
        .window_command(BotCommand::ListBotChats {
            bot_id: bot.id,
            limit: 50,
            cursor: None,
            view: Some(model::View {
                include_global: false,
                workspace: f.store.home,
                filter: model::Filter::Assigned,
                search: String::new(),
                cursor: None,
            }),
        })
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(page.view.unwrap().total, 1);
    let row = page.chats[0].activity.as_ref().unwrap();
    assert!(row.page_name.is_none());
    assert_eq!(
        row.origin.as_ref().unwrap().title_snapshot,
        entity.title_snapshot
    );
    f.store.deleted.store(false, Ordering::Relaxed);
    assert_eq!(
        items[0].status,
        koru_bots_engine::references::ReferenceStatus::Replied
    );
    assert!(matches!(
        call(C::ReconcileOriginLink {
            thread,
            observed_present: true,
            store_doc_rev: 5
        }),
        Ok(R::OriginLink {
            link_state: koru_ai_wire::bot_threads::LinkState::Linked,
            link_doc_rev: 5,
            link_seq: 1,
            ..
        })
    ));
}

#[test]
fn uploaded_files_bind_to_real_messages_replay_and_recall_without_legacy_state() {
    let f = Fixture::new();
    let bot = creation(f.gateway.window_command(form(&f)).unwrap())
        .bot
        .unwrap();
    let id = ChatAttachmentId::new();
    run(&f, bot.main_chat, upload(id)).unwrap();
    let command = C::Send {
        workspace: None,
        from_card: None,
        mentions: Vec::new(),
        id: Uuid::new_v4(),
        bot: bot.id,
        thread: bot.main_chat,
        body: "file".into(),
        in_reply_to: None,
        attachments: vec![serde_json::json!(id.as_uuid())],
        references: vec![],
    };
    let R::Accepted {
        message, replayed, ..
    } = f
        .gateway
        .thread_command(&principal(), command.clone(), |_| Ok(()))
        .ok()
        .unwrap()
    else {
        panic!()
    };
    assert!(!replayed);
    let R::Accepted {
        message: again,
        replayed,
        ..
    } = f
        .gateway
        .thread_command(&principal(), command, |_| Ok(()))
        .ok()
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(message, again);
    assert!(replayed);
    assert_eq!(
        run(&f, bot.main_chat, Operation::Remove(id)).unwrap_err(),
        Error::NotAllowed
    );
    assert!(
        run(
            &f,
            bot.main_chat,
            Operation::Restage {
                id,
                new_id: ChatAttachmentId::new()
            }
        )
        .unwrap()
        .is_some()
    );
    let R::History { messages, .. } = f
        .gateway
        .thread_command(
            &principal(),
            C::History {
                thread: bot.main_chat,
                before: None,
            },
            |_| Ok(()),
        )
        .ok()
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(messages.len(), 1);
    let attachment: koru_ai_core::ChatAttachment =
        serde_json::from_value(messages[0].content.attachments[0].clone()).unwrap();
    assert_eq!(attachment.id, id);
    assert_eq!(attachment.message_id.unwrap().as_uuid(), message);
    assert_eq!(attachment.ordinal, Some(0));
}

#[test]
fn workspace_source_is_fresh_for_new_sends_but_cannot_revoke_a_retained_receipt() {
    let mut f = Fixture::new();
    let bot = creation(f.gateway.window_command(form(&f)).unwrap())
        .bot
        .unwrap();
    let source = *f.store.origins.lock().unwrap().keys().next().unwrap();
    let first = ChatAttachmentId::new();
    let second = ChatAttachmentId::new();
    for id in [first, second] {
        run(
            &f,
            bot.main_chat,
            Operation::Workspace(koru_ai_wire::FromWorkspaceAttachmentRequest {
                id,
                workspace: f.store.home,
                document: source,
            }),
        )
        .unwrap();
    }
    let command = |id| C::Send {
        workspace: None,
        from_card: None,
        mentions: Vec::new(),
        id: Uuid::new_v4(),
        bot: bot.id,
        thread: bot.main_chat,
        body: "workspace file".into(),
        in_reply_to: None,
        attachments: vec![serde_json::json!(id)],
        references: vec![],
    };
    let sent = command(first.as_uuid());
    assert!(
        f.gateway
            .thread_command(&principal(), sent.clone(), |_| Ok(()))
            .is_ok()
    );
    f.store.deleted.store(true, Ordering::Relaxed);
    assert!(matches!(
        f.gateway
            .thread_command(&principal(), command(second.as_uuid()), |_| Ok(())),
        Err(crate::bots_engine::window::readiness::Refusal::Engine(
            Error::NotAllowed
        ))
    ));
    f.gateway.files = Arc::new(crate::bots_engine::attachments::files::tests::Memory::new(
        &f.gateway.root,
    ));
    assert!(matches!(
        f.gateway.thread_command(&principal(), sent, |_| Ok(())),
        Ok(R::Accepted { replayed: true, .. })
    ));
}

#[test]
fn startup_collects_unaccepted_uploads_but_preserves_recent_drafts_and_sent_bytes() {
    let mut f = Fixture::new();
    let bot = creation(f.gateway.window_command(form(&f)).unwrap())
        .bot
        .unwrap();
    let native = f.gateway.attachments.clone();
    let unavailable = Arc::new(AtomicBool::new(true));
    let flag = unavailable.clone();
    f.gateway.attachments = Arc::new(move |request| {
        if flag.load(Ordering::Relaxed)
            && matches!(
                &request.command,
                koru_bots_engine::attachments::Command::Stage(_)
                    | koru_bots_engine::attachments::Command::Collect { .. }
            )
        {
            return Err(Error::EngineUnavailable);
        }
        native(request)
    });
    let orphan = ChatAttachmentId::new();
    assert_eq!(
        run(&f, bot.main_chat, upload(orphan)).unwrap_err(),
        Error::EngineUnavailable
    );
    unavailable.store(false, Ordering::Relaxed);
    let recent = ChatAttachmentId::new();
    let sent = ChatAttachmentId::new();
    for id in [recent, sent] {
        run(&f, bot.main_chat, upload(id)).unwrap();
    }
    assert!(
        f.gateway
            .thread_command(
                &principal(),
                C::Send {
                    workspace: None,
                    from_card: None,
                    mentions: Vec::new(),
                    id: Uuid::new_v4(),
                    bot: bot.id,
                    thread: bot.main_chat,
                    body: "keep".into(),
                    in_reply_to: None,
                    attachments: vec![serde_json::json!(sent.as_uuid())],
                    references: vec![]
                },
                |_| Ok(())
            )
            .is_ok()
    );
    let path = |id: ChatAttachmentId| {
        f.gateway
            .root
            .join("bots/attachments")
            .join(bot.main_chat.to_storage())
            .join(id.to_storage())
    };
    assert!(f.gateway.files.canonical(&path(orphan)).is_ok());
    f.gateway
        .recover_attachment_files(koru_ai_core::Timestamp::now().millis(), || false)
        .unwrap();
    assert!(f.gateway.files.canonical(&path(orphan)).is_err());
    assert!(f.gateway.files.canonical(&path(recent)).is_ok());
    assert!(f.gateway.files.canonical(&path(sent)).is_ok());
    assert_eq!(
        run(&f, bot.main_chat, upload(orphan)).unwrap_err(),
        Error::NotAllowed
    );
    assert!(
        f.gateway.files.canonical(&path(orphan)).is_err(),
        "a late upload is cleaned after tombstone refusal"
    );
    run(&f, bot.main_chat, Operation::Remove(recent)).unwrap();
    assert!(f.gateway.files.canonical(&path(recent)).is_err());
    assert!(f.gateway.files.canonical(&path(sent)).is_ok());
}
