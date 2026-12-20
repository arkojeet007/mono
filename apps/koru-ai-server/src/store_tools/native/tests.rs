// SPDX-License-Identifier: MPL-2.0
use super::*;
use koru_store_server::memory::MemoryStore;

#[test]
fn drained_native_create_cannot_enqueue_late_or_change_its_binding() {
    let (memory, authority, _) = setup();
    let backend = native_store_backend(memory.client(), authority.clone());
    let prepared = backend
        .prepare_native_write(
            "create_document",
            serde_json::json!({
                "workspace_id": authority.workspace, "title": "Late result"
            }),
        )
        .unwrap();
    let identity = NativeStoreIdentity {
        candidate: DocumentId::new(),
        scope: "native-drain-test".into(),
        request_key: uuid::Uuid::new_v4().to_string(),
    };
    let fingerprint = *blake3::Hash::from_hex(&prepared.description().fingerprint)
        .unwrap()
        .as_bytes();
    let binding = identity
        .binding(
            authority.owner_scope,
            authority.workspace,
            NativeEffectKind::CreateDocument,
            fingerprint,
        )
        .unwrap();
    let drain = binding.clone();
    let receipt = memory
        .with_store(move |store| store.drain_native_effect(&drain, Timestamp::now()).unwrap())
        .unwrap();
    assert_eq!(receipt.binding, binding);
    assert!(matches!(
        backend.execute_native_write(&prepared, identity.clone()),
        Err(NativeWriteError::Refused(_))
    ));
    let mut changed = identity;
    changed.candidate = DocumentId::new();
    assert!(matches!(
        backend.execute_native_write(&prepared, changed),
        Err(NativeWriteError::Refused(_))
    ));
    let workspace = authority.workspace;
    assert!(
        memory
            .with_store(move |store| store.documents(workspace).unwrap())
            .unwrap()
            .is_empty()
    );
}

#[test]
fn native_edit_checks_the_exact_fence_before_revision_or_update_validation() {
    let (memory, authority, _) = setup();
    let native = NativeStore {
        client: memory.client(),
        authority: authority.clone(),
        required_tags: Vec::new(),
        task_writes: None,
    };
    let identity = NativeStoreIdentity {
        candidate: DocumentId::new(),
        scope: "native-drain-edit".into(),
        request_key: uuid::Uuid::new_v4().to_string(),
    };
    let fingerprint = [7; 32];
    let binding = identity
        .binding(
            authority.owner_scope,
            authority.workspace,
            NativeEffectKind::EditDocument,
            fingerprint,
        )
        .unwrap();
    memory
        .with_store(move |store| {
            store
                .drain_native_effect(&binding, Timestamp::now())
                .unwrap()
        })
        .unwrap();
    // The target does not exist and the causal bytes are invalid. An exact deny
    // still resolves the delayed effect before any document can be opened.
    let error = native
        .persist_update_at_version(
            authority.workspace,
            identity.candidate,
            Vec::new(),
            Vec::new(),
            identity.clone(),
            fingerprint,
        )
        .err()
        .unwrap();
    assert!(matches!(error, NativeWriteError::Refused(_)));
    assert_eq!(error.error().code, "forbidden");
    assert!(
        native
            .persist_update_at_version(
                authority.workspace,
                identity.candidate,
                Vec::new(),
                Vec::new(),
                identity,
                [8; 32]
            )
            .is_err()
    );
}

fn setup() -> (MemoryStore, NativeStoreAuthority, ProfileId) {
    let memory = MemoryStore::open("native-authority-memory").unwrap();
    let (authority, other) = memory
        .with_store(|store| {
            let at = Timestamp::now();
            let profile = store
                .create_profile("First", None, None, koru_store_core::Locale::default(), at)
                .unwrap()
                .id;
            let other = store
                .create_profile("Second", None, None, koru_store_core::Locale::default(), at)
                .unwrap()
                .id;
            let workspace = store.create_workspace(profile, "Work", at).unwrap().id;
            (
                NativeStoreAuthority {
                    directed: None,
                    owner_scope: store.local_user_scope().unwrap(),
                    expected_profile: profile,
                    workspace,
                },
                other,
            )
        })
        .unwrap();
    (memory, authority, other)
}

#[test]
fn native_adapter_checks_current_placement_inside_effect_owner_and_refuses_before_seed() {
    let (memory, authority, other) = setup();
    let backend = native_store_backend(memory.client(), authority.clone());
    let prepared = backend
        .prepare_native_write(
            "create_document",
            serde_json::json!({"workspace_id":authority.workspace,"title":"Result"}),
        )
        .unwrap();
    let workspace = authority.workspace;
    memory
        .with_store(move |store| store.move_workspace(workspace, other).unwrap())
        .unwrap();
    let identity = NativeStoreIdentity {
        candidate: DocumentId::new(),
        scope: "native-test".into(),
        request_key: uuid::Uuid::new_v4().to_string(),
    };
    assert!(matches!(
        backend.execute_native_write(&prepared, identity),
        Err(NativeWriteError::Refused(_))
    ));
    assert!(
        memory
            .with_store(move |store| store.documents(workspace).unwrap())
            .unwrap()
            .is_empty()
    );
}

#[test]
fn native_target_visibility_inherits_ancestor_trash_and_denies_other_owner() {
    let (memory, authority, _) = setup();
    let workspace = authority.workspace;
    let (parent, child) = memory
        .with_store(move |store| {
            let (parent, _) = store
                .create_document(workspace, "Parent", "page", None, None, Timestamp::now())
                .unwrap();
            let (child, _) = store
                .create_document(
                    workspace,
                    "Child",
                    "page",
                    Some(parent),
                    None,
                    Timestamp::now(),
                )
                .unwrap();
            (parent, child)
        })
        .unwrap();
    let native = NativeStore {
        client: memory.client(),
        authority: authority.clone(),
        required_tags: Vec::new(),
        task_writes: None,
    };
    assert!(native.document_entry(workspace, child).unwrap().is_some());
    let bot = crate::bots::BotAuthorityAdapter::from_device(
        memory.client(),
        &uuid::Uuid::new_v4().to_string(),
    )
    .unwrap();
    let page = koru_ai_core::bots::BotPage {
        workspace,
        document: child,
    };
    use koru_ai_core::bots::BotAuthority;
    assert!(
        bot.inspect(&[workspace], std::slice::from_ref(&page))
            .unwrap()
            .page(&page)
            .is_ok()
    );
    memory
        .with_store(move |store| {
            store
                .trash_document_entry(workspace, parent, Timestamp::now(), None)
                .unwrap()
        })
        .unwrap();
    assert!(native.document_entry(workspace, child).unwrap().is_none());
    assert!(native.snapshot(workspace, child).is_err());
    assert!(
        bot.inspect(&[workspace], std::slice::from_ref(&page))
            .unwrap()
            .page(&page)
            .is_err()
    );
    let stranger = NativeStore {
        client: memory.client(),
        authority: NativeStoreAuthority {
            directed: None,
            owner_scope: UserScopeId::new(),
            ..authority
        },
        required_tags: Vec::new(),
        task_writes: None,
    };
    assert!(stranger.workspace(workspace).is_err());
    assert!(native.persist_update(workspace, child, Vec::new()).is_err());
}

/// **A page a Bot's native tool creates reaches a window that has the
/// workspace open, and its edit reaches a window that has the page open**:
/// both run inside the Store worker, and each tells its room once, before
/// the tool hears the answer, as the Store's own routes do.
#[test]
fn a_native_page_and_its_edit_are_told_to_the_open_rooms_once() {
    let (memory, authority, _) = setup();
    let workspace = authority.workspace;
    let manifest = memory
        .with_store(move |store| {
            let id = store.manifest_id(workspace).unwrap();
            store.snapshot(workspace, id).unwrap()
        })
        .unwrap();
    let mut replica = koru_store_core::manifest::Manifest::from_snapshot(&manifest).unwrap();
    let mut window = memory.join_manifest(workspace);
    let backend = native_store_backend(memory.client(), authority.clone());
    let prepared = backend
        .prepare_native_write(
            "create_document",
            serde_json::json!({"workspace_id": workspace, "title": "Native result"}),
        )
        .unwrap();
    let identity = NativeStoreIdentity {
        candidate: DocumentId::new(),
        scope: "native-announce".into(),
        request_key: uuid::Uuid::new_v4().to_string(),
    };
    let page = identity.candidate;
    backend.execute_native_write(&prepared, identity).unwrap();
    let told = window.told();
    assert_eq!(told.len(), 1, "the manifest room is told once");
    replica.import(&told[0]).unwrap();
    assert!(replica.contains_document(page));

    // An edit at the exact revision, as the native edit tool makes it.
    let mut open = memory.join_document(page);
    let snapshot = memory
        .with_store(move |store| store.snapshot(workspace, page).unwrap())
        .unwrap();
    let doc = loro::LoroDoc::new();
    doc.import(&snapshot).unwrap();
    let before = doc.oplog_vv();
    doc.get_text("native-announce").insert(0, "edited").unwrap();
    doc.commit();
    let update = doc.export(loro::ExportMode::updates(&before)).unwrap();
    let native = NativeStore {
        client: memory.client(),
        authority,
        required_tags: Vec::new(),
        task_writes: None,
    };
    let edit = NativeStoreIdentity {
        candidate: page,
        scope: "native-announce-edit".into(),
        request_key: uuid::Uuid::new_v4().to_string(),
    };
    native
        .persist_update_at_version(
            workspace,
            page,
            before.encode(),
            update.clone(),
            edit,
            [9; 32],
        )
        .unwrap();
    assert_eq!(
        open.told(),
        vec![update],
        "the page's room is told the edit once"
    );
    assert!(window.told().is_empty(), "an edit is not a manifest change");
}

fn wait_for_sweep(memory: &MemoryStore, workspace: WorkspaceId) {
    let ticket = memory
        .request_sweep(workspace)
        .expect("in-memory store projection is active");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !memory.swept(workspace, ticket) {
        assert!(
            std::time::Instant::now() < deadline,
            "task projection sweep timed out"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}
#[test]
fn drained_replace_version_and_note_cannot_reach_any_effect() {
    use koru_core::{BlobHash, Node, Parent, WorkspaceDoc};
    #[derive(Clone, Copy, PartialEq)]
    enum Write {
        Replace,
        Version,
        Note,
    }
    for write in [Write::Replace, Write::Version, Write::Note] {
        for drain in [false, true] {
            let (memory, authority, _) = setup();
            let workspace = authority.workspace;
            let page = add_task_page(&memory, workspace, "Page", "Question");
            let file = memory
                .with_store(move |store| {
                    store
                        .create_document(workspace, "File", "file", None, None, Timestamp::now())
                        .unwrap()
                        .0
                })
                .unwrap();
            let native = NativeStore {
                client: memory.client(),
                authority: authority.clone(),
                required_tags: Vec::new(),
                task_writes: None,
            };
            let mut doc =
                WorkspaceDoc::from_snapshot(&native.snapshot(workspace, page).unwrap()).unwrap();
            let parent = Parent::Node(doc.children(Parent::Root).unwrap()[0]);
            let seed = doc.version();
            let block = doc
                .insert(
                    parent,
                    Node::image(BlobHash("a".repeat(64)), "image/png", Some(1), Some(1)).unwrap(),
                )
                .unwrap();
            memory
                .client()
                .apply_document_update(
                    workspace,
                    page,
                    doc.export_updates_since(&seed).unwrap(),
                    Timestamp::now(),
                )
                .unwrap()
                .unwrap();
            let before = doc.version();
            doc.replace_image_bytes(block, BlobHash("b".repeat(64)), "image/png", 2, 2)
                .unwrap();
            let update = doc.export_updates_since(&before).unwrap();
            let mut open = memory.join_document(page);
            let mut manifest = memory.join_manifest(workspace);
            let note = write == Write::Note;
            let identity = NativeStoreIdentity {
                candidate: if note { DocumentId::new() } else { page },
                scope: "native-proof".into(),
                request_key: uuid::Uuid::new_v4().to_string(),
            };
            let binding = identity
                .binding(
                    authority.owner_scope,
                    workspace,
                    if note {
                        NativeEffectKind::CreateDocument
                    } else {
                        NativeEffectKind::EditDocument
                    },
                    [10; 32],
                )
                .unwrap();
            let held = binding.clone();
            let expected = before.encode();
            let release = || {
                native.effect(held.clone(), move |store, announcements| {
                    let at = Timestamp::now();
                    match write {
                        Write::Replace => {
                            store
                                .apply_native_update_at_version(
                                    &held,
                                    &expected,
                                    update.clone(),
                                    at,
                                    koru_store_core::ports::UpdateOrigin::Store,
                                )
                                .map_err(native_update_error)?;
                            announcements.document(page, update);
                        }
                        Write::Version => {
                            store
                                .capture_history(
                                    workspace,
                                    page,
                                    None,
                                    HistoryReason::Manual,
                                    at,
                                    Some("held"),
                                    None,
                                    Some("held"),
                                )
                                .map_err(|e| NativeWriteError::Unconfirmed(e.into()))?;
                        }
                        Write::Note => {
                            let ensured = store
                                .ensure_native_file_note(&held, file, at)
                                .map_err(|e| NativeWriteError::Unconfirmed(e.into()))?;
                            assert!(ensured.created);
                            announcements.manifest(workspace, ensured.delta);
                        }
                    }
                    Ok(())
                })
            };
            let manifest_id = memory
                .with_store(move |store| store.manifest_id(workspace).unwrap())
                .unwrap();
            let observe = || {
                memory
                    .with_store(move |store| {
                        (
                            store.version(workspace, page).unwrap(),
                            store
                                .history_entries(workspace, page, None, 100)
                                .unwrap()
                                .len(),
                            store.document_entry(workspace, file).unwrap().unwrap().note,
                            store.documents(workspace).unwrap().len(),
                            store.version(workspace, manifest_id).unwrap(),
                        )
                    })
                    .unwrap()
            };
            let original = observe();
            assert_eq!(original.0, before);
            assert_eq!(original.2, None);
            if drain {
                memory
                    .with_store(move |store| {
                        store
                            .drain_native_effect(&binding, Timestamp::now())
                            .unwrap()
                    })
                    .unwrap();
                assert!(
                    matches!(release(),Err(NativeWriteError::Refused(e)) if e.code=="forbidden")
                );
                assert_eq!(observe(), original);
                assert!(open.told().is_empty());
                assert!(manifest.told().is_empty());
            } else {
                release().unwrap();
                let after = observe();
                assert_eq!(after.0 != original.0, write == Write::Replace);
                assert_eq!(after.1 > original.1, !note);
                assert_eq!(after.2.is_some(), note);
                assert_eq!(after.3, original.3 + usize::from(note));
                assert_eq!(after.4 != original.4, note);
                assert_eq!(open.told().len(), usize::from(write == Write::Replace));
                assert_eq!(manifest.told().len(), usize::from(note));
            }
        }
    }
}

fn add_task_page(
    memory: &MemoryStore,
    workspace: WorkspaceId,
    title: &str,
    task_text: &str,
) -> DocumentId {
    let (doc_id, _) = memory
        .with_store(move |store| {
            store
                .create_document(workspace, title, "page", None, None, Timestamp::now())
                .unwrap()
        })
        .unwrap();
    let mut doc = koru_core::WorkspaceDoc::create(
        koru_core::WorkspaceId::from_uuid(workspace.as_uuid()),
        title,
    )
    .unwrap();
    let root = doc
        .insert(
            koru_core::Parent::Root,
            koru_core::Node::document(title).unwrap(),
        )
        .unwrap();
    let task_id = doc
        .insert(
            koru_core::Parent::Node(root),
            koru_core::Node::task(task_text).unwrap(),
        )
        .unwrap();
    doc.set_attr(
        task_id,
        &koru_core::Attr::new(
            koru_core::attributes::KEY_TASK,
            koru_core::AttrValue::Text("explicit".into()),
        ),
    )
    .unwrap();
    let update = doc.export_snapshot().unwrap();
    memory
        .client()
        .apply_document_update(workspace, doc_id, update, Timestamp::now())
        .unwrap()
        .unwrap();
    wait_for_sweep(memory, workspace);
    doc_id
}

fn add_file_entry(
    client: &StoreWorkerClient,
    workspace: WorkspaceId,
    name: &str,
    mime: &str,
    bytes: &[u8],
) -> (DocumentId, BlobHash) {
    let payload = bytes.to_vec();
    let mime_owned = mime.to_owned();
    let name_owned = name.to_owned();
    let blob = client
        .with_store(move |store| {
            store
                .put_blob(
                    workspace,
                    &payload,
                    &mime_owned,
                    Some(&name_owned),
                    Timestamp::now(),
                    None,
                )
                .unwrap()
        })
        .unwrap();
    let hash = blob.hash;
    let hash_str = hash.as_str().to_owned();
    let name_for_doc = name.to_owned();
    let mime_for_doc = mime.to_owned();
    let (doc_id, _) = client
        .with_store(move |store| {
            store
                .create_document(
                    workspace,
                    &name_for_doc,
                    koru_core::explore::KIND_FILE,
                    None,
                    None,
                    Timestamp::now(),
                )
                .unwrap()
        })
        .unwrap();
    let mut doc = koru_core::WorkspaceDoc::create(
        koru_core::WorkspaceId::from_uuid(workspace.as_uuid()),
        name,
    )
    .unwrap();
    let (algo, hex) = hash_str
        .split_once(':')
        .expect("stored blob hash is algo:hex");
    doc.insert(
        koru_core::Parent::Root,
        koru_core::Node::file(name, koru_core::BlobHash::new(algo, hex), &mime_for_doc).unwrap(),
    )
    .unwrap();
    let update = doc.export_snapshot().unwrap();
    client
        .apply_document_update(workspace, doc_id, update, Timestamp::now())
        .unwrap()
        .unwrap();
    (doc_id, hash)
}

#[test]
fn native_task_reads_return_fixture_rows_and_enforce_workspace_and_pre_post_authority() {
    let (memory, authority, other_profile) = setup();
    let workspace = authority.workspace;
    let foreign_workspace = memory
        .with_store(move |store| {
            store
                .create_workspace(other_profile, "Foreign", Timestamp::now())
                .unwrap()
                .id
        })
        .unwrap();
    let expected_profile = authority.expected_profile;
    let sibling_workspace = memory
        .with_store(move |store| {
            store
                .create_workspace(expected_profile, "Sibling", Timestamp::now())
                .unwrap()
                .id
        })
        .unwrap();

    add_task_page(&memory, workspace, "Brief", "Prepare daily brief");
    add_task_page(&memory, sibling_workspace, "Other", "Hidden sibling task");

    let native = NativeStore {
        client: memory.client(),
        authority: authority.clone(),
        required_tags: Vec::new(),
        task_writes: None,
    };
    let page = native
        .query_tasks(TaskQuery {
            workspaces: vec![workspace],
            ..TaskQuery::default()
        })
        .unwrap();
    assert_eq!(page.rows.len(), 1);
    assert_eq!(page.rows[0].title, "Prepare daily brief");
    assert_eq!(page.rows[0].workspace, workspace);

    // Direct NativeStore calls refuse empty or foreign workspace selectors.
    let empty_err = native
        .query_tasks(TaskQuery::default())
        .expect_err("empty workspace list must never query all workspaces");
    assert_eq!(empty_err.code, "permission_denied");
    let foreign_err = native
        .query_tasks(TaskQuery {
            workspaces: vec![foreign_workspace],
            ..TaskQuery::default()
        })
        .expect_err("foreign workspace must refuse");
    assert_eq!(foreign_err.code, "permission_denied");
    let mixed_err = native
        .query_tasks(TaskQuery {
            workspaces: vec![workspace, sibling_workspace],
            ..TaskQuery::default()
        })
        .expect_err("mixed workspace list including a non-home workspace must refuse");
    assert_eq!(mixed_err.code, "permission_denied");

    // Through WorkspaceToolExecutor with selected home workspace, omitted
    // workspace_ids narrows to the home workspace rather than querying all.
    let executor =
        WorkspaceToolExecutor::new(native_store_backend(memory.client(), authority.clone()));
    let request =
        RequestContext::selected("local", "bot-test", [Scope::ReadDocuments], [workspace]);
    let result = executor
        .invoke(&request, "list_tasks", serde_json::json!({}))
        .unwrap();
    let tasks = result["tasks"].as_array().unwrap();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0]["title"], "Prepare daily brief");

    // Post-check: a placement change while the projection runs discards
    // previously gathered rows and refuses instead of returning them.
    let client_for_query = memory.client();
    let raced = native.query_tasks_with(
        TaskQuery {
            workspaces: vec![workspace],
            ..TaskQuery::default()
        },
        |query| {
            let gathered = flatten(client_for_query.query_tasks(query))?;
            assert_eq!(gathered.rows.len(), 1);
            memory
                .with_store(move |store| store.move_workspace(workspace, other_profile).unwrap())
                .unwrap();
            Ok(gathered)
        },
    );
    assert_eq!(raced.unwrap_err().code, "permission_denied");

    // Pre-check: subsequent calls under changed placement also refuse.
    let after_move = native.query_tasks(TaskQuery {
        workspaces: vec![workspace],
        ..TaskQuery::default()
    });
    assert_eq!(after_move.unwrap_err().code, "permission_denied");
}

#[test]
fn native_file_reads_return_metadata_and_bytes_and_refuse_foreign_or_moved_access() {
    use base64::Engine as _;

    let root = tempfile::tempdir().unwrap();
    let worker = koru_store_server::StoreWorker::new(koru_store_server::WorkerConfig::embedded(
        root.path().to_owned(),
        "internal-debug",
    ))
    .spawn()
    .unwrap();
    let client = worker.client();
    let (authority, other_profile, foreign_workspace) = client
        .with_store(|store| {
            let at = Timestamp::now();
            let profile = store
                .create_profile("First", None, None, koru_store_core::Locale::default(), at)
                .unwrap()
                .id;
            let other = store
                .create_profile("Second", None, None, koru_store_core::Locale::default(), at)
                .unwrap()
                .id;
            let workspace = store.create_workspace(profile, "Work", at).unwrap().id;
            let foreign = store.create_workspace(other, "Foreign", at).unwrap().id;
            (
                NativeStoreAuthority {
                    directed: None,
                    owner_scope: store.local_user_scope().unwrap(),
                    expected_profile: profile,
                    workspace,
                },
                other,
                foreign,
            )
        })
        .unwrap();
    let workspace = authority.workspace;

    let (file_id, _home_hash) = add_file_entry(
        &client,
        workspace,
        "notes.txt",
        "text/plain",
        b"hello native file bytes",
    );
    let (_foreign_file_id, foreign_hash) = add_file_entry(
        &client,
        foreign_workspace,
        "secret.txt",
        "text/plain",
        b"foreign secret",
    );

    let executor =
        WorkspaceToolExecutor::new(native_store_backend(client.clone(), authority.clone()));
    let request =
        RequestContext::selected("local", "bot-test", [Scope::ReadDocuments], [workspace]);

    let listed = executor
        .invoke(
            &request,
            "list_files",
            serde_json::json!({ "workspace_id": workspace.to_storage() }),
        )
        .unwrap();
    let files = listed["files"].as_array().unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0]["file_id"], file_id.to_storage());
    assert_eq!(files[0]["name"], "notes.txt");
    assert_eq!(files[0]["size"], 23);

    let searched = executor
        .invoke(
            &request,
            "search_files",
            serde_json::json!({ "workspace_id": workspace.to_storage(), "query": "NOTES" }),
        )
        .unwrap();
    assert_eq!(searched["files"].as_array().unwrap().len(), 1);

    let meta = executor
        .invoke(
            &request,
            "get_file",
            serde_json::json!({
                "workspace_id": workspace.to_storage(),
                "file_id": file_id.to_storage(),
            }),
        )
        .unwrap();
    assert_eq!(meta["name"], "notes.txt");

    let chunk = executor
        .invoke(
            &request,
            "read_file",
            serde_json::json!({
                "workspace_id": workspace.to_storage(),
                "file_id": file_id.to_storage(),
                "offset": 6,
                "length": 6,
            }),
        )
        .unwrap();
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(chunk["base64"].as_str().unwrap())
        .unwrap();
    assert_eq!(decoded, b"native");
    assert_eq!(chunk["total_bytes"], 23);
    assert_eq!(chunk["eof"], false);

    // Foreign workspace and foreign content hash refuse.
    let native = NativeStore {
        client: client.clone(),
        authority: authority.clone(),
        required_tags: Vec::new(),
        task_writes: None,
    };
    assert_eq!(
        native.blobs(foreign_workspace).unwrap_err().code,
        "permission_denied"
    );
    assert_eq!(
        native
            .get_blob(foreign_workspace, foreign_hash.clone())
            .unwrap_err()
            .code,
        "permission_denied"
    );
    assert!(
        native.get_blob(workspace, foreign_hash).is_err(),
        "a hash belonging only to another workspace cannot be read through home workspace"
    );

    // Trashed file is excluded from live file listing and reads.
    client
        .with_store(move |store| {
            store
                .trash_document_entry(workspace, file_id, Timestamp::now(), None)
                .unwrap()
        })
        .unwrap();
    let after_trash = executor
        .invoke(
            &request,
            "list_files",
            serde_json::json!({ "workspace_id": workspace.to_storage() }),
        )
        .unwrap();
    assert!(after_trash["files"].as_array().unwrap().is_empty());
    assert!(
        executor
            .invoke(
                &request,
                "read_file",
                serde_json::json!({
                    "workspace_id": workspace.to_storage(),
                    "file_id": file_id.to_storage(),
                }),
            )
            .is_err()
    );

    // Placement change refuses blobs/get_blob.
    client
        .with_store(move |store| store.move_workspace(workspace, other_profile).unwrap())
        .unwrap();
    assert_eq!(
        native.blobs(workspace).unwrap_err().code,
        "permission_denied"
    );

    drop(native);
    drop(executor);
    drop(client);
    assert_eq!(worker.join(), koru_store_server::WorkerExit::Clean);
}

#[test]
fn native_store_keeps_ordinary_write_and_history_escape_methods_unavailable() {
    let (memory, authority, _) = setup();
    let workspace = authority.workspace;
    let doc = DocumentId::new();
    let native = NativeStore {
        client: memory.client(),
        authority,
        required_tags: Vec::new(),
        task_writes: None,
    };

    assert_eq!(
        native
            .create_document(workspace, "Title".into(), "page".into(), None)
            .unwrap_err()
            .code,
        "native_operation_unsupported"
    );
    assert_eq!(
        native.manifest_id(workspace).unwrap_err().code,
        "native_operation_unsupported"
    );
    assert_eq!(
        native.ensure_file_note(workspace, doc).unwrap_err().code,
        "native_operation_unsupported"
    );
    assert_eq!(
        native
            .seed_document(EmbeddedSeedDocument {
                workspace,
                title: "Seed".into(),
                kind: "page".into(),
                parent: None,
                index: None,
                idempotency_key: "key".into(),
                request_hash: "hash".into(),
                initial_update: Vec::new(),
                attribution: None,
            })
            .err()
            .unwrap()
            .code,
        "native_operation_unsupported"
    );
    assert_eq!(
        native
            .persist_update(workspace, doc, Vec::new())
            .unwrap_err()
            .code,
        "native_operation_unsupported"
    );
    assert_eq!(
        native
            .capture_history(
                workspace,
                doc,
                CaptureHistory {
                    reason: "manual".into(),
                    frontiers: None,
                    label: None,
                    message: None,
                    boundary: None,
                },
            )
            .unwrap_err()
            .code,
        "native_operation_unsupported"
    );
    assert_eq!(
        native
            .history(workspace, doc, HistoryQuery::default())
            .unwrap_err()
            .code,
        "native_operation_unsupported"
    );
    assert_eq!(
        native
            .history_snapshot(workspace, HistoryEntryId::new())
            .unwrap_err()
            .code,
        "native_operation_unsupported"
    );
    assert_eq!(
        native.status().unwrap_err().code,
        "native_operation_unsupported"
    );
}

#[test]
fn native_task_store_supports_standalone_tasks_task_lists_and_enforces_page_scope() {
    let (memory, authority, _) = setup();
    let workspace = authority.workspace;
    let ws = workspace.to_storage();

    // Seed an unselected user page containing a task.
    let (page_id, _) = memory
        .with_store(move |store| {
            store
                .create_document(workspace, "Roadmap", "page", None, None, Timestamp::now())
                .unwrap()
        })
        .unwrap();
    let mut page_doc = koru_core::WorkspaceDoc::create(
        koru_core::WorkspaceId::from_uuid(workspace.as_uuid()),
        "Roadmap",
    )
    .unwrap();
    let root = page_doc
        .insert(
            koru_core::Parent::Root,
            koru_core::Node::document("Roadmap").unwrap(),
        )
        .unwrap();
    let page_task = page_doc
        .insert(
            koru_core::Parent::Node(root),
            koru_core::Node::paragraph("Page task").unwrap(),
        )
        .unwrap();
    koru_core::tasks::ensure_task(
        &mut page_doc,
        page_task,
        koru_core::attributes::TaskReason::Explicit,
    )
    .unwrap();
    memory
        .client()
        .apply_document_update(
            workspace,
            page_id,
            page_doc.export_snapshot().unwrap(),
            Timestamp::now(),
        )
        .unwrap()
        .unwrap();

    // Bot with Default access (no selected pages): can manage task lists and
    // standalone tasks, but cannot mutate tasks inside an unselected user page.
    let executor = WorkspaceToolExecutor::new(native_task_store_backend(
        memory.client(),
        authority.clone(),
        NativePageEditScope::Selected(Default::default()),
    ));
    let ctx = koru_mcp_server::RequestContext::selected(
        "local",
        "koru-bots-engine",
        [Scope::ReadDocuments, Scope::EditDocuments],
        [workspace],
    );

    let list = executor
        .invoke(
            &ctx,
            "create_task_list",
            serde_json::json!({"workspace_id": ws, "name": "Ops", "color": "blue"}),
        )
        .expect("Bot creates task list");
    let list_id = list["list"]["list_id"].as_str().unwrap().to_owned();
    assert_eq!(list["list"]["name"], "Ops");
    assert_eq!(list["list"]["color"], "blue");

    let renamed = executor
        .invoke(
            &ctx,
            "update_task_list",
            serde_json::json!({"workspace_id": ws, "list_id": list_id, "name": "Operations", "color": "teal"}),
        )
        .expect("Bot renames task list");
    assert_eq!(renamed["list"]["name"], "Operations");
    assert_eq!(renamed["list"]["color"], "teal");

    let listed = executor
        .invoke(
            &ctx,
            "list_task_lists",
            serde_json::json!({"workspace_id": ws}),
        )
        .expect("Bot lists task lists");
    assert_eq!(listed["lists"].as_array().unwrap().len(), 1);
    assert_eq!(listed["lists"][0]["name"], "Operations");

    let created = executor
        .invoke(
            &ctx,
            "create_task",
            serde_json::json!({
                "workspace_id": ws,
                "title": "Rotate keys",
                "due": {"type": "date", "value": "2026-12-20"},
                "priority": "high",
                "list": list_id,
                "color": "red",
                "today": true,
            }),
        )
        .expect("Bot creates standalone task in list");
    let task_doc = created["task"]["document_id"].as_str().unwrap().to_owned();
    let task_node = created["task"]["node_id"].as_str().unwrap().to_owned();
    assert_ne!(task_doc, page_id.to_storage());
    assert_eq!(created["task"]["list"], list_id);
    assert_eq!(created["task"]["priority"], "high");

    // Verify no extra user page was created (only the initial "Roadmap" page).
    let pages: Vec<_> = memory
        .with_store(move |store| store.documents(workspace).unwrap())
        .unwrap()
        .into_iter()
        .filter(|e| e.kind == koru_core::explore::KIND_DOCUMENT)
        .collect();
    assert_eq!(pages.len(), 1);
    assert_eq!(pages[0].id, page_id);

    // Updating and deleting the standalone task succeed under Default access.
    let updated = executor
        .invoke(
            &ctx,
            "update_task",
            serde_json::json!({
                "workspace_id": ws,
                "document_id": task_doc,
                "node_id": task_node,
                "expected": "Rotate keys",
                "done": true,
            }),
        )
        .expect("Bot updates standalone task");
    assert_eq!(updated["task"]["lifecycle"], "completed");

    let deleted = executor
        .invoke(
            &ctx,
            "delete_task",
            serde_json::json!({
                "workspace_id": ws,
                "document_id": task_doc,
                "node_id": task_node,
                "expected": "Rotate keys",
            }),
        )
        .expect("Bot deletes standalone task");
    assert_eq!(deleted["deleted"], true);

    // Updating or deleting a task inside an unselected user page is refused.
    let denied_update = executor
        .invoke(
            &ctx,
            "update_task",
            serde_json::json!({
                "workspace_id": ws,
                "document_id": page_id.to_storage(),
                "node_id": page_task.to_storage(),
                "expected": "Page task",
                "done": true,
            }),
        )
        .unwrap_err();
    assert_eq!(denied_update.code, "permission_denied");

    // With Workspace page edit scope, updating the page task succeeds.
    let workspace_exec = WorkspaceToolExecutor::new(native_task_store_backend(
        memory.client(),
        authority,
        NativePageEditScope::Workspace,
    ));
    let allowed = workspace_exec
        .invoke(
            &ctx,
            "update_task",
            serde_json::json!({
                "workspace_id": ws,
                "document_id": page_id.to_storage(),
                "node_id": page_task.to_storage(),
                "expected": "Page task",
                "done": true,
            }),
        )
        .expect("Workspace-scoped Bot updates page task");
    assert_eq!(allowed["task"]["lifecycle"], "completed");
}

/// Hold a prepared single-page update outside the owner. Draining before
/// release must stop even the before-marker, not just the conditional edit.
#[test]
fn drained_restore_and_image_insertion_never_reach_the_first_effect() {
    use koru_core::{Node, Parent, WorkspaceDoc};
    for restore in [true, false] {
        let (memory, authority, _) = setup();
        let workspace = authority.workspace;
        let page = add_task_page(&memory, workspace, "Page", "Question");

        let native = NativeStore {
            client: memory.client(),
            authority: authority.clone(),
            required_tags: Vec::new(),
            task_writes: None,
        };
        let original = native.snapshot(workspace, page).unwrap();
        let mut doc = WorkspaceDoc::from_snapshot(&original).unwrap();
        let parent = Parent::Node(doc.children(Parent::Root).unwrap()[0]);
        if restore {
            let initial = doc.version();
            doc.insert(parent, Node::task("Later").unwrap()).unwrap();
            memory
                .client()
                .apply_document_update(
                    workspace,
                    page,
                    doc.export_updates_since(&initial).unwrap(),
                    Timestamp::now(),
                )
                .unwrap()
                .unwrap();
        }
        let mut open = memory.join_document(page);
        let before = doc.version();
        if restore {
            doc.restore_snapshot_forward(&original).unwrap();
        } else {
            doc.insert(
                parent,
                Node::image(
                    koru_core::BlobHash("a".repeat(64)),
                    "image/png",
                    Some(1),
                    Some(1),
                )
                .unwrap(),
            )
            .unwrap();
        }
        assert_ne!(doc.version(), before);
        let update = doc.export_updates_since(&before).unwrap();
        let identity = NativeStoreIdentity {
            candidate: page,
            scope: "native-proof".into(),
            request_key: uuid::Uuid::new_v4().to_string(),
        };
        let binding = identity
            .binding(
                authority.owner_scope,
                workspace,
                NativeEffectKind::EditDocument,
                [9; 32],
            )
            .unwrap();
        let held = binding.clone();
        let expected = before.encode();
        let release = || {
            native.effect(held.clone(), move |store, announcements| {
                if restore {
                    store
                        .capture_history(
                            workspace,
                            page,
                            None,
                            HistoryReason::RestoreBefore,
                            Timestamp::now(),
                            None,
                            None,
                            Some("held"),
                        )
                        .map_err(|e| NativeWriteError::Refused(e.into()))?;
                }
                store
                    .apply_native_update_at_version(
                        &held,
                        &expected,
                        update.clone(),
                        Timestamp::now(),
                        koru_store_core::ports::UpdateOrigin::Store,
                    )
                    .map_err(native_update_error)?;
                announcements.document(page, update);
                if restore {
                    store
                        .capture_history(
                            workspace,
                            page,
                            None,
                            HistoryReason::RestoreAfter,
                            Timestamp::now(),
                            Some("held"),
                            None,
                            Some("held"),
                        )
                        .map_err(|e| NativeWriteError::Unconfirmed(e.into()))?;
                }
                Ok(())
            })
        };
        let history = || {
            memory
                .with_store(move |store| {
                    store
                        .history_entries(workspace, page, None, 100)
                        .unwrap()
                        .len()
                })
                .unwrap()
        };
        let count = history();
        let drain = binding.clone();
        let receipt = memory
            .with_store(move |store| store.drain_native_effect(&drain, Timestamp::now()).unwrap())
            .unwrap();
        assert_eq!(receipt.binding, binding);
        assert!(matches!(release(),Err(NativeWriteError::Refused(e)) if e.code=="forbidden"));
        assert_eq!(
            WorkspaceDoc::from_snapshot(&native.snapshot(workspace, page).unwrap())
                .unwrap()
                .version(),
            before
        );
        assert_eq!(history(), count);
        assert!(open.told().is_empty());
    }
}
