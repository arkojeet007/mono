// SPDX-License-Identifier: MPL-2.0

//! Opt-in physical local-search journey. All data stays in one fresh retained
//! fixture. This is deliberately an example, never part of cargo test.

#[path = "../src/composition/directory_fs.rs"]
mod directory_fs;
#[path = "../src/composition/directory_search.rs"]
mod directory_search;

use axum::{
    body::Body,
    http::{Request, StatusCode, header},
};
use koru_api_gateway_core::directory_roots::DirectoryFs;
use koru_api_gateway_core::{Admission, GatewayState, MANAGE_WORKSPACES_SCOPE, now_millis};
use koru_api_wire::directory_roots::*;
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};
use tower::ServiceExt as _;

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

struct Host {
    state: Arc<GatewayState>,
    token: String,
    stopped: bool,
}
impl Host {
    fn open(root: &Path, cache: &Path) -> Result<Self> {
        let store = koru_store_server::StoreWorker::new(koru_store_server::WorkerConfig::embedded(
            root.to_owned(),
            "internal-debug",
        ))
        .spawn()?;
        let state = GatewayState::new("internal-debug".into(), store);
        let files: Arc<dyn DirectoryFs> = Arc::new(directory_fs::NativeDirectoryFs);
        state.set_directory_fs(files.clone());
        let index = directory_search::DirectorySearchService::open(cache, files)
            .map_err(|error| format!("index composition failed: {}", error.message))?;
        state.set_directory_search(Arc::new(index));
        let scopes = [
            READ_SCOPE,
            WRITE_SCOPE,
            MANAGE_WORKSPACES_SCOPE,
            "store.read_documents",
        ]
        .map(str::to_owned);
        let (token, _) = state.sessions.mint_admitted(
            "local search acceptance",
            &scopes,
            Admission::Vouched,
            now_millis(),
        );
        Ok(Self {
            state,
            token,
            stopped: false,
        })
    }
    async fn call(
        &self,
        token: &str,
        method: &str,
        uri: &str,
        value: Option<Value>,
    ) -> Result<(StatusCode, Value)> {
        let mut request = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::AUTHORIZATION, format!("Bearer {token}"));
        let body = match value {
            Some(value) => {
                request = request.header(header::CONTENT_TYPE, "application/json");
                Body::from(serde_json::to_vec(&value)?)
            }
            None => Body::empty(),
        };
        let response = koru_api_gateway_core::router(self.state.clone())
            .oneshot(request.body(body)?)
            .await?;
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), 8 * 1024 * 1024).await?;
        Ok((
            status,
            if bytes.is_empty() {
                Value::Null
            } else {
                serde_json::from_slice(&bytes)?
            },
        ))
    }
    async fn ok(&self, method: &str, uri: &str, body: Option<Value>) -> Result<Value> {
        let (status, value) = self.call(&self.token, method, uri, body).await?;
        if !status.is_success() {
            return Err(format!("{method} {uri}: {status}; code={}", value["code"]).into());
        }
        Ok(value)
    }
    async fn roots(&self) -> Result<DirectoryRootsSnapshot> {
        Ok(serde_json::from_value(
            self.ok("GET", "/v1/directory-roots", None).await?,
        )?)
    }
    async fn attach(&self, workspace: WorkspaceId, path: &Path) -> Result<DirectoryRoot> {
        let revision = self.roots().await?.revision;
        let roots: DirectoryRootsSnapshot = serde_json::from_value(
            self.ok(
                "POST",
                "/v1/directory-roots",
                Some(json!(AttachDirectory {
                    workspace,
                    path: DirectoryPath::from_path(path),
                    expected_revision: revision,
                    release_dormant: None,
                })),
            )
            .await?,
        )?;
        Ok(roots
            .roots
            .into_iter()
            .find(|row| row.root.workspace == workspace)
            .unwrap()
            .root)
    }
    async fn refresh(&self, workspace: WorkspaceId) -> Result {
        self.ok(
            "POST",
            "/v1/directory-roots/refresh",
            Some(json!(RefreshDirectories { workspace })),
        )
        .await?;
        Ok(())
    }
    async fn stats(&self, workspace: WorkspaceId) -> Result<DirectoryIndexStats> {
        Ok(serde_json::from_value(
            self.ok(
                "POST",
                "/v1/directory-roots/index-stats",
                Some(json!(RefreshDirectories { workspace })),
            )
            .await?,
        )?)
    }
    async fn ready(&self, workspace: WorkspaceId) -> Result<DirectoryIndexStats> {
        let deadline = Instant::now() + Duration::from_secs(180);
        loop {
            let value = self.stats(workspace).await?;
            if !value.roots.is_empty()
                && value
                    .roots
                    .iter()
                    .all(|root| root.phase == DirectoryIndexPhase::Ready)
            {
                return Ok(value);
            }
            if value.roots.iter().any(|root| {
                matches!(
                    root.phase,
                    DirectoryIndexPhase::Failed | DirectoryIndexPhase::Unavailable
                )
            }) {
                return Err(format!("scan failed: {:?}", value.roots).into());
            }
            if Instant::now() > deadline {
                return Err("index completion timed out".into());
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
    async fn query(&self, workspace: WorkspaceId, query: &str) -> Result<DirectorySearchPage> {
        Ok(serde_json::from_value(
            self.ok(
                "POST",
                "/v1/directory-roots/search",
                Some(json!(DirectorySearchQuery {
                    workspace,
                    query: query.into(),
                    offset: 0,
                    limit: 100,
                })),
            )
            .await?,
        )?)
    }
    async fn remove(&self, root: DirectoryRootId) -> Result {
        let expected_revision = self.roots().await?.revision;
        self.ok(
            "POST",
            "/v1/directory-roots/remove",
            Some(json!(RemoveDirectoryRoot {
                expected_revision,
                id: root
            })),
        )
        .await?;
        Ok(())
    }
    fn stop(&mut self) -> Result {
        self.state.stop_workers();
        self.stopped = true;
        if self.state.join_store() != Some(koru_store_server::WorkerExit::Clean) {
            return Err("Store failed to stop cleanly".into());
        }
        Ok(())
    }
}
impl Drop for Host {
    fn drop(&mut self) {
        if !self.stopped {
            self.state.stop_workers();
            let _ = self.state.join_store();
        }
    }
}
fn passed(check: &str) {
    println!("{}", json!({"check":check,"status":"passed"}));
}

fn local_target(root: DirectoryRootId, relative: &str) -> DirectoryTarget {
    DirectoryTarget {
        root,
        relative: DirectoryPath::from_path(Path::new(relative)),
    }
}
async fn create_item(
    host: &Host,
    target: DirectoryTarget,
    kind: DirectoryCreateKind,
) -> Result<DirectoryEntryInfo> {
    Ok(serde_json::from_value(
        host.ok(
            "POST",
            "/v1/directory-roots/create-entry",
            Some(json!(CreateDirectoryEntry { target, kind })),
        )
        .await?,
    )?)
}
async fn inspect_item(host: &Host, target: &DirectoryTarget) -> Result<DirectoryEntryInfo> {
    Ok(serde_json::from_value(
        host.ok(
            "POST",
            "/v1/directory-roots/inspect-entry",
            Some(json!(target)),
        )
        .await?,
    )?)
}
async fn read_item(host: &Host, target: &DirectoryTarget) -> Result<DirectoryFile> {
    Ok(serde_json::from_value(
        host.ok("POST", "/v1/directory-roots/read-file", Some(json!(target)))
            .await?,
    )?)
}
async fn save_item(
    host: &Host,
    target: &DirectoryTarget,
    baseline: &str,
    bytes: &[u8],
) -> Result<DirectoryWriteResult> {
    Ok(serde_json::from_value(
        host.ok(
            "POST",
            "/v1/directory-roots/save-file",
            Some(json!(SaveDirectoryFile {
                target: target.clone(),
                expected_fingerprint: baseline.into(),
                bytes: bytes.to_vec(),
            })),
        )
        .await?,
    )?)
}
async fn write_item(host: &Host, target: &DirectoryTarget, bytes: &[u8]) -> Result<DirectoryFile> {
    let before = read_item(host, target).await?;
    Ok(save_item(host, target, &before.fingerprint, bytes)
        .await?
        .file)
}

/// No explicit Refresh is called here: successful native operations notify the
/// existing index worker, and the known directory rename scans its subtree.
async fn mutation_journey(
    host: &Host,
    workspace: WorkspaceId,
    root: &DirectoryRoot,
    disk: &Path,
) -> Result {
    let folder = local_target(root.id, "i4-old");
    let source = local_target(root.id, "i4-old/Source日.txt");
    let denied = local_target(root.id, "i4-denied.txt");
    let requests = [
        ("/v1/directory-roots/inspect-entry", json!(&source)),
        (
            "/v1/directory-roots/create-entry",
            json!(CreateDirectoryEntry {
                target: denied.clone(),
                kind: DirectoryCreateKind::File
            }),
        ),
        (
            "/v1/directory-roots/rename-entry",
            json!(RenameDirectoryEntry {
                source: source.clone(),
                destination: denied.clone(),
                expected_identity: "denied-before-io".into()
            }),
        ),
    ];
    for admission in [Admission::Ordinary, Admission::Vouched] {
        let grants = if matches!(admission, Admission::Ordinary) {
            vec![READ_SCOPE.into(), WRITE_SCOPE.into()]
        } else {
            vec![]
        };
        let (token, _) =
            host.state
                .sessions
                .mint_admitted("I4 denied probe", &grants, admission, now_millis());
        for (uri, body) in &requests {
            assert_eq!(
                host.call(&token, "POST", uri, Some(body.clone())).await?.0,
                StatusCode::FORBIDDEN
            );
        }
    }
    let (read_only, _) = host.state.sessions.mint_admitted(
        "I4 read only",
        &[READ_SCOPE.into()],
        Admission::Vouched,
        now_millis(),
    );
    for (uri, body) in &requests[1..] {
        assert_eq!(
            host.call(&read_only, "POST", uri, Some(body.clone()))
                .await?
                .0,
            StatusCode::FORBIDDEN
        );
    }
    assert!(!disk.join("i4-denied.txt").exists());
    let created_folder = create_item(host, folder.clone(), DirectoryCreateKind::Directory).await?;
    assert_eq!(created_folder.entry.kind, DirectoryEntryKind::Directory);
    assert!(!created_folder.identity.is_empty());
    let created_file = create_item(host, source.clone(), DirectoryCreateKind::File).await?;
    assert_eq!(created_file.entry.bytes, 0);
    assert!(fs::read(disk.join("i4-old/Source日.txt"))?.is_empty());
    assert!(fs::read_dir(disk.join("i4-old"))?.count() == 1);
    assert_eq!(
        host.call(&read_only, "POST", requests[0].0, Some(json!(&source)))
            .await?
            .0,
        StatusCode::OK
    );
    for (target, kind) in [
        (source.clone(), DirectoryCreateKind::File),
        (folder.clone(), DirectoryCreateKind::Directory),
    ] {
        let (status, failure) = host
            .call(
                &host.token,
                "POST",
                "/v1/directory-roots/create-entry",
                Some(json!(CreateDirectoryEntry { target, kind })),
            )
            .await?;
        assert!(status.is_client_error());
        assert_eq!(failure["code"], "already_exists");
    }
    assert!(fs::read(disk.join("i4-old/Source日.txt"))?.is_empty());
    passed(
        "I4 inspect requires explicit read admission; create/rename require explicit write; empty creation and collisions preserve existing items",
    );

    let before = write_item(host, &source, b"i4orbit original file").await?;
    let inspected = inspect_item(host, &source).await?;
    let destination = local_target(root.id, "I4-OLD/Renamed日.txt");
    let receipt: DirectoryRenameResult = serde_json::from_value(
        host.ok(
            "POST",
            "/v1/directory-roots/rename-entry",
            Some(json!(RenameDirectoryEntry {
                source: local_target(root.id, "I4-OLD/source日.TXT"),
                destination,
                expected_identity: inspected.identity.clone(),
            })),
        )
        .await?,
    )?;
    assert_eq!(
        receipt.source.relative.to_path_buf()?,
        Path::new("i4-old").join("Source日.txt")
    );
    assert_eq!(
        receipt.entry.entry.relative.to_path_buf()?,
        Path::new("i4-old").join("Renamed日.txt")
    );
    assert_eq!(receipt.entry.identity, inspected.identity);
    let renamed = DirectoryTarget {
        root: root.id,
        relative: receipt.entry.entry.relative.clone(),
    };
    let after = read_item(host, &renamed).await?;
    assert_eq!(after.bytes, before.bytes);
    assert_eq!(
        after.fingerprint, before.fingerprint,
        "a pure rename preserves the original save baseline"
    );
    let saved = save_item(
        host,
        &renamed,
        &before.fingerprint,
        b"i4orbit prior alias update",
    )
    .await?;
    let updated = b"i4orbit updated file";
    let case_alias = local_target(root.id, "I4-OLD/renamed日.TXT");
    save_item(host, &case_alias, &saved.file.fingerprint, updated).await?;
    host.ready(workspace).await?;
    let alias_hits = host.query(workspace, "i4orbit").await?.hits;
    assert_eq!(alias_hits.len(), 1);
    assert_eq!(alias_hits[0].target, renamed);
    assert_eq!(fs::read(disk.join("i4-old/Renamed日.txt"))?, updated);
    assert!(!disk.join("i4-old/Source日.txt").exists());
    passed(
        "I4 canonical file rename retains native identity and exact save baseline; Save with the original baseline succeeds at the new target",
    );

    let stale_destination = local_target(root.id, "i4-old/stale.txt");
    let (status, failure) = host
        .call(
            &host.token,
            "POST",
            "/v1/directory-roots/rename-entry",
            Some(json!(RenameDirectoryEntry {
                source: renamed.clone(),
                destination: stale_destination,
                expected_identity: inspected.identity,
            })),
        )
        .await?;
    assert!(
        status.is_client_error(),
        "Save replaced the prior native object, so its old identity must be refused"
    );
    assert_eq!(failure["code"], "changed_on_disk");
    assert!(!disk.join("i4-old/stale.txt").exists());
    let collision = local_target(root.id, "i4-old/collision.txt");
    create_item(host, collision.clone(), DirectoryCreateKind::File).await?;
    write_item(host, &collision, b"i4 collision guard").await?;
    let current = inspect_item(host, &renamed).await?;
    let (status, failure) = host
        .call(
            &host.token,
            "POST",
            "/v1/directory-roots/rename-entry",
            Some(json!(RenameDirectoryEntry {
                source: renamed.clone(),
                destination: collision.clone(),
                expected_identity: current.identity,
            })),
        )
        .await?;
    assert!(status.is_client_error());
    assert_eq!(failure["code"], "already_exists");
    assert_eq!(fs::read(disk.join("i4-old/Renamed日.txt"))?, updated);
    assert_eq!(
        fs::read(disk.join("i4-old/collision.txt"))?,
        b"i4 collision guard"
    );
    passed(
        "I4 stale rename identity and occupied destination refuse without changing either file's bytes",
    );

    create_item(
        host,
        local_target(root.id, "i4-keep"),
        DirectoryCreateKind::Directory,
    )
    .await?;
    let keep = local_target(root.id, "i4-keep/keep.txt");
    create_item(host, keep.clone(), DirectoryCreateKind::File).await?;
    write_item(host, &keep, b"i4orbit unrelated sibling").await?;
    create_item(
        host,
        local_target(root.id, "i4-old/nested"),
        DirectoryCreateKind::Directory,
    )
    .await?;
    let leaf = local_target(root.id, "i4-old/nested/leaf.txt");
    create_item(host, leaf.clone(), DirectoryCreateKind::File).await?;
    write_item(host, &leaf, b"i4orbit nested descendant").await?;
    host.ready(workspace).await?;
    let before_rows = host.stats(workspace).await?.rows;
    let before_hits = host.query(workspace, "i4orbit").await?.hits;
    assert_eq!(before_hits.len(), 3);
    // The renamed prefix changes matching of an ancestor ignore rule. This
    // uncached descendant must be discovered, not just remapped from cache.
    fs::write(
        disk.join(".gitignore"),
        "ignored.txt\ni4-old/newly-included.txt\n",
    )?;
    fs::write(disk.join("i4-old/newly-included.txt"), b"i4freshpolicy")?;
    assert!(
        host.query(workspace, "i4freshpolicy")
            .await?
            .hits
            .is_empty()
    );
    let folder_info = inspect_item(host, &folder).await?;
    let rename_started = Instant::now();
    let receipt: DirectoryRenameResult = serde_json::from_value(
        host.ok(
            "POST",
            "/v1/directory-roots/rename-entry",
            Some(json!(RenameDirectoryEntry {
                source: folder.clone(),
                destination: local_target(root.id, "i4-new"),
                expected_identity: folder_info.identity,
            })),
        )
        .await?,
    )?;
    assert_eq!(receipt.source.relative.to_path_buf()?, Path::new("i4-old"));
    let final_stats = host.ready(workspace).await?;
    assert_eq!(
        final_stats.rows,
        before_rows + 1,
        "old subtree rows retire; newly included file contributes one row"
    );
    let hits = host.query(workspace, "i4orbit").await?.hits;
    assert_eq!(hits.len(), 3);
    assert!(hits.iter().any(|hit| {
        hit.target
            .relative
            .to_path_buf()
            .is_ok_and(|path| path == Path::new("i4-new").join("nested/leaf.txt"))
    }));
    assert!(hits.iter().any(|hit| {
        hit.target
            .relative
            .to_path_buf()
            .is_ok_and(|path| path == Path::new("i4-keep").join("keep.txt"))
    }));
    assert!(hits.iter().all(|hit| {
        hit.target
            .relative
            .to_path_buf()
            .is_ok_and(|path| !path.starts_with("i4-old"))
    }));
    assert!(host.query(workspace, "i4-old").await?.hits.is_empty());
    assert_eq!(host.query(workspace, "i4freshpolicy").await?.hits.len(), 1);
    assert_eq!(
        fs::read(disk.join("i4-keep/keep.txt"))?,
        b"i4orbit unrelated sibling"
    );
    assert_eq!(fs::read(disk.join("i4-new/Renamed日.txt"))?, updated);
    println!(
        "{}",
        json!({"known_directory_rename_index_ms":rename_started.elapsed().as_millis(),"rows_before":before_rows,"rows_after":final_stats.rows})
    );
    passed(
        "I4 known directory rename updates descendant body/name paths and newly included files without Refresh; old rows retire and unrelated sibling results/bytes survive",
    );
    Ok(())
}

async fn journey(root: &Path) -> Result {
    let a = root.join("alpha");
    let b = root.join("beta");
    fs::create_dir(&a)?;
    fs::create_dir(&b)?;
    fs::create_dir(a.join("sub"))?;
    fs::write(a.join("README"), "quasar extensionless café 日本語")?;
    fs::write(a.join("binary.bin"), b"\0binarysecret")?;
    fs::write(a.join(".env"), "excludedsecret")?;
    fs::write(a.join("ignored.txt"), "ignoredsecret")?;
    fs::write(a.join(".gitignore"), "ignored.txt\n")?;
    fs::write(a.join("sub/child.txt"), "nested nebula")?;
    fs::write(b.join("other.txt"), "betasecret quasar")?;
    // Index budgets are intentionally independent of the editor's small-file cap.
    for (name, size, token) in [
        ("two.txt", 2 * 1024 * 1024, "twomegabyte"),
        ("five.txt", 5 * 1024 * 1024, "fivemegabyte"),
        ("over.txt", 5 * 1024 * 1024 + 1, "overbudgetsecret"),
    ] {
        let mut bytes = vec![b' '; size];
        bytes[..token.len()].copy_from_slice(token.as_bytes());
        fs::write(a.join(name), bytes)?;
    }
    let mut host = Host::open(&root.join("store"), &root.join("directory-search.db"))?;
    assert!(
        host.state
            .public_capabilities()
            .iter()
            .any(|c| c == SEARCH_CAPABILITY)
    );
    let profile = host
        .ok(
            "POST",
            "/v1/profiles",
            Some(json!({"name":"Local search probe"})),
        )
        .await?;
    let mut workspaces = Vec::new();
    for name in ["Alpha", "Beta"] {
        let value = host
            .ok(
                "POST",
                "/v1/workspaces",
                Some(json!({"owner":profile["id"],"name":name})),
            )
            .await?;
        workspaces.push(serde_json::from_value::<WorkspaceId>(value["id"].clone())?);
    }
    let wa = workspaces[0];
    let wb = workspaces[1];
    let ra = host.attach(wa, &a).await?;
    let rb = host.attach(wb, &b).await?;
    let requests = [
        (
            "/v1/directory-roots/search",
            json!(DirectorySearchQuery {
                workspace: wa,
                query: "quasar".into(),
                offset: 0,
                limit: 20
            }),
        ),
        (
            "/v1/directory-roots/refresh",
            json!(RefreshDirectories { workspace: wa }),
        ),
        (
            "/v1/directory-roots/index-stats",
            json!(RefreshDirectories { workspace: wa }),
        ),
    ];
    for admission in [Admission::Ordinary, Admission::Vouched] {
        let requested = if matches!(admission, Admission::Ordinary) {
            vec![READ_SCOPE.into(), WRITE_SCOPE.into()]
        } else {
            vec![]
        };
        let (token, _) = host.state.sessions.mint_admitted(
            "unprivileged probe",
            &requested,
            admission,
            now_millis(),
        );
        for (uri, body) in &requests {
            assert_eq!(
                host.call(&token, "POST", uri, Some(body.clone())).await?.0,
                StatusCode::FORBIDDEN
            );
        }
    }
    let (read_only, _) = host.state.sessions.mint_admitted(
        "read only probe",
        &[READ_SCOPE.into()],
        Admission::Vouched,
        now_millis(),
    );
    assert_eq!(
        host.call(
            &read_only,
            "POST",
            requests[1].0,
            Some(requests[1].1.clone())
        )
        .await?
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(host.stats(wa).await?.rows, 0);
    passed(
        "ordinary/MCP-style and default-vouched sessions cannot query, refresh or inspect local index; refresh also requires write grant",
    );

    let scan = Instant::now();
    host.refresh(wa).await?;
    host.refresh(wb).await?;
    let stats = host.ready(wa).await?;
    host.ready(wb).await?;
    assert!(stats.rows >= 7 && stats.disk_bytes > 0);
    println!(
        "{}",
        json!({"initial_index_ms":scan.elapsed().as_millis(),"rows":stats.rows,"disk_bytes_including_sidecars":stats.disk_bytes})
    );
    let hits = host.query(wa, "quasar").await?.hits;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].target.root, ra.id);
    assert_eq!(hits[0].name, "README");
    for text in ["café", "日本語", "twomegabyte", "fivemegabyte", "nested"] {
        assert!(
            !host.query(wa, text).await?.hits.is_empty(),
            "missing {text}"
        );
    }
    for text in [
        "binarysecret",
        "excludedsecret",
        "ignoredsecret",
        "overbudgetsecret",
        "betasecret",
    ] {
        assert!(
            host.query(wa, text).await?.hits.is_empty(),
            "unexpected {text}"
        );
    }
    for text in ["binary", "sub", "over"] {
        assert!(!host.query(wa, text).await?.hits.is_empty());
    }
    assert_eq!(
        host.query(wb, "betasecret").await?.hits[0].target.root,
        rb.id
    );
    passed(
        "workspace-scoped typed hits; names, extensionless/Unicode bodies, 2/5MiB budgets; binary/hidden/ignored/overbudget bodies absent",
    );
    let native = host
        .ok(
            "POST",
            "/v1/search",
            Some(json!({"text":"quasar","workspaces":[wa],"include_ai":false,"recent_queries":20})),
        )
        .await?;
    assert_eq!(native["page"]["hits"], json!([]));
    assert_eq!(native["recent_queries"], json!([]));
    assert!(
        native["sources"]
            .as_array()
            .unwrap()
            .iter()
            .any(|source| source["source"] == "store" && source["state"] == "complete")
    );
    assert!(!serde_json::to_string(&native)?.contains("README"));
    assert!(!serde_json::to_string(&native)?.contains(&ra.id.to_string()));
    passed("local hit identities and file names do not enter the native search response");

    // A new object at the same pathname must not inherit the old body's cache,
    // even when its byte length and modification timestamp are deliberately
    // preserved. Keep both owned byte versions in this disposable fixture.
    let original = fs::metadata(a.join("README"))?;
    let original_modified = original.modified()?;
    fs::rename(a.join("README"), a.join(".original-readme"))?;
    let mut replacement = vec![b' '; original.len() as usize];
    replacement[..8].copy_from_slice(b"newcomet");
    fs::write(a.join("README"), &replacement)?;
    fs::OpenOptions::new()
        .write(true)
        .open(a.join("README"))?
        .set_times(fs::FileTimes::new().set_modified(original_modified))?;
    assert_eq!(
        fs::metadata(a.join("README"))?.modified()?,
        original_modified
    );
    assert!(host.query(wa, "quasar").await?.hits.is_empty());
    assert_eq!(host.query(wa, "README").await?.hits.len(), 1);
    fs::rename(a.join("README"), a.join("replacement-retained.txt"))?;
    fs::rename(a.join(".original-readme"), a.join("README"))?;
    host.refresh(wa).await?;
    host.ready(wa).await?;
    assert_eq!(host.query(wa, "quasar").await?.hits.len(), 1);
    passed(
        "same-path, same-length, same-mtime replacement cannot reuse the previous file body's cache",
    );

    fs::write(a.join(".gitignore"), "ignored.txt\nREADME\n")?;
    assert!(host.query(wa, "quasar").await?.hits.is_empty());
    fs::write(a.join(".gitignore"), "ignored.txt\n")?;
    fs::rename(a.join("README"), a.join("renamed.txt"))?;
    host.refresh(wa).await?;
    host.ready(wa).await?;
    let hits = host.query(wa, "quasar").await?.hits;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].name, "renamed.txt");
    passed(
        "fresh ignore checks suppress cached hits immediately; refresh reconciles external rename without stale-path revival",
    );

    mutation_journey(&host, wa, &ra, &a).await?;

    let bulk = a.join("bulk");
    fs::create_dir(&bulk)?;
    for i in 0..10_000 {
        fs::write(bulk.join(format!("entry-{i:05}.txt")), b"bulkfixture")?;
    }
    let started = Instant::now();
    host.refresh(wa).await?;
    let mut query_ms = Vec::new();
    for _ in 0..20 {
        let now = Instant::now();
        let _ = host.query(wb, "betasecret").await?;
        query_ms.push(now.elapsed().as_micros() as u64);
    }
    let stats = host.ready(wa).await?;
    query_ms.sort_unstable();
    assert!(
        stats.rows >= 10_008,
        "completed scan returned only {} rows",
        stats.rows
    );
    println!(
        "{}",
        json!({"ten_thousand_scan_ms":started.elapsed().as_millis(),"concurrent_query_p95_us":query_ms[18],"rows":stats.rows,"disk_bytes_including_sidecars":stats.disk_bytes})
    );
    let bulk_query = Instant::now();
    let page = host.query(wa, "bulkfixture").await?;
    assert_eq!(page.hits.len(), 100);
    assert!(page.next_offset.is_some());
    println!(
        "{}",
        json!({"hundred_body_hits_query_ms":bulk_query.elapsed().as_millis()})
    );
    host.refresh(wa).await?;
    host.remove(ra.id).await?;
    assert!(host.query(wa, "bulkfixture").await?.hits.is_empty());
    assert!(host.query(wa, "quasar").await?.hits.is_empty());
    assert_eq!(
        fs::read(a.join("renamed.txt"))?,
        "quasar extensionless café 日本語".as_bytes()
    );
    assert_eq!(host.query(wb, "betasecret").await?.hits.len(), 1);
    passed(
        "10,000-entry scan and concurrent queries; removing an indexing root cancels stale publication, preserves files and unrelated root",
    );
    host.stop()?;
    drop(host);
    let mut host = Host::open(
        &root.join("store"),
        &root.join("rebuilt-directory-search.db"),
    )?;
    assert_eq!(host.roots().await?.roots.len(), 1);
    assert_eq!(host.stats(wb).await?.rows, 0);
    host.refresh(wb).await?;
    host.ready(wb).await?;
    assert_eq!(host.query(wb, "betasecret").await?.hits.len(), 1);
    host.stop()?;
    passed("fresh cache rebuild after restart preserves authoritative bindings and all disk files");
    Ok(())
}

#[tokio::main]
async fn main() -> Result {
    let mut args = std::env::args_os().skip(1);
    let path = args
        .next()
        .ok_or("pass one fresh absolute fixture directory")?;
    if args.next().is_some() {
        return Err("expected exactly one fixture directory".into());
    }
    let path = Path::new(&path);
    if !path.is_absolute() || path.exists() {
        return Err("fixture must be fresh and absolute".into());
    }
    fs::create_dir(path)?;
    let started = Instant::now();
    journey(path).await?;
    println!(
        "{}",
        json!({"status":"passed","elapsed_ms":started.elapsed().as_millis(),"fixture":"retained","real_cloud_provider_and_ui":"pending"})
    );
    Ok(())
}
