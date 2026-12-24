// SPDX-License-Identifier: MPL-2.0

//! Opt-in physical backend journey, never a cargo test. Pass one fresh absolute
//! directory. All Store state and files stay there and are retained for review.
//! Existing host admission creates fixture sessions; production routers enforce
//! their actual scope gates. No Agent, listener, browser, or UI is composed.

#[path = "../src/composition/directory_fs.rs"]
mod directory_fs;

use axum::{
    body::Body,
    http::{Request, StatusCode, header},
};
use koru_api_gateway_core::{
    Admission, GatewayState, MANAGE_WORKSPACES_SCOPE, WORKSPACE_DESTROY_SCOPE,
    directory_roots::{DirectoryFs, DirectoryResult},
    now_millis,
};
use koru_api_wire::directory_roots::*;
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Instant,
};
use tower::ServiceExt as _;

type ProbeResult<T = ()> = Result<T, Box<dyn std::error::Error>>;
const NOTES: &[u8] = b"\xef\xbb\xbfhello\r\nworld\nlast\r";

#[derive(Default)]
struct CountedFs {
    calls: [AtomicUsize; 8],
}

impl CountedFs {
    fn counts(&self) -> [usize; 8] {
        std::array::from_fn(|i| self.calls[i].load(Ordering::SeqCst))
    }
    fn count(&self, i: usize) {
        self.calls[i].fetch_add(1, Ordering::SeqCst);
    }
}

impl DirectoryFs for CountedFs {
    fn check_file(
        &self,
        root: &DirectoryRoot,
        relative: &DirectoryPath,
    ) -> DirectoryResult<DirectoryFile> {
        self.count(5);
        directory_fs::NativeDirectoryFs.check_file(root, relative)
    }
    fn save_file(
        &self,
        root: &DirectoryRoot,
        request: &SaveDirectoryFile,
    ) -> DirectoryResult<DirectoryWriteResult> {
        self.count(6);
        directory_fs::NativeDirectoryFs.save_file(root, request)
    }
    fn copy_file(
        &self,
        root: &DirectoryRoot,
        request: &CopyDirectoryFile,
    ) -> DirectoryResult<DirectoryWriteResult> {
        self.count(7);
        directory_fs::NativeDirectoryFs.copy_file(root, request)
    }
    fn external_path(
        &self,
        root: &DirectoryRoot,
        relative: &DirectoryPath,
    ) -> DirectoryResult<DirectoryPath> {
        self.count(0);
        directory_fs::NativeDirectoryFs.external_path(root, relative)
    }
    fn identify(
        &self,
        path: &DirectoryPath,
    ) -> DirectoryResult<(DirectoryPath, DirectoryRootIdentity)> {
        self.count(1);
        directory_fs::NativeDirectoryFs.identify(path)
    }
    fn resolve(
        &self,
        path: &DirectoryPath,
        roots: &[DirectoryRootState],
    ) -> DirectoryResult<ResolvedDirectory> {
        self.count(2);
        directory_fs::NativeDirectoryFs.resolve(path, roots)
    }
    fn entries(
        &self,
        root: &DirectoryRoot,
        relative: &DirectoryPath,
    ) -> DirectoryResult<DirectoryListing> {
        self.count(3);
        directory_fs::NativeDirectoryFs.entries(root, relative)
    }
    fn read_file(
        &self,
        root: &DirectoryRoot,
        relative: &DirectoryPath,
    ) -> DirectoryResult<DirectoryFile> {
        self.count(4);
        directory_fs::NativeDirectoryFs.read_file(root, relative)
    }
}

struct Host {
    state: Arc<GatewayState>,
    port: Arc<CountedFs>,
    first_party: String,
    stopped: bool,
}

impl Host {
    fn open(root: &Path) -> ProbeResult<Self> {
        let worker = koru_store_server::StoreWorker::new(
            koru_store_server::WorkerConfig::embedded(root.to_path_buf(), "internal-debug"),
        )
        .spawn()?;
        let state = GatewayState::new("internal-debug".into(), worker);
        let port = Arc::new(CountedFs::default());
        assert!(state.set_directory_fs(port.clone()));
        let scopes = [
            READ_SCOPE,
            WRITE_SCOPE,
            MANAGE_WORKSPACES_SCOPE,
            WORKSPACE_DESTROY_SCOPE,
            "store.read_documents",
        ]
        .map(str::to_owned);
        let (first_party, _) = state.sessions.mint_admitted(
            "directory acceptance first party",
            &scopes,
            Admission::Vouched,
            now_millis(),
        );
        Ok(Self {
            state,
            port,
            first_party,
            stopped: false,
        })
    }

    fn stop(&mut self) -> ProbeResult {
        self.state.stop_workers();
        let result = self.state.join_store();
        self.stopped = true;
        if result != Some(koru_store_server::WorkerExit::Clean) {
            return Err(format!("Store did not join cleanly: {result:?}").into());
        }
        Ok(())
    }

    async fn call(
        &self,
        bearer: &str,
        method: &str,
        uri: &str,
        body: Option<Value>,
    ) -> ProbeResult<(StatusCode, Value)> {
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::AUTHORIZATION, format!("Bearer {bearer}"));
        let request = if let Some(body) = body {
            request
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(&body)?))?
        } else {
            request.body(Body::empty())?
        };
        let response = koru_api_gateway_core::router(self.state.clone())
            .oneshot(request)
            .await?;
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), 4 * 1024 * 1024).await?;
        let body = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes)?
        };
        Ok((status, body))
    }

    async fn ok(&self, method: &str, uri: &str, body: Option<Value>) -> ProbeResult<Value> {
        let (status, body) = self.call(&self.first_party, method, uri, body).await?;
        if !status.is_success() {
            // No bearer or body is ever logged, even on a failed probe.
            return Err(format!("{method} {uri} returned {status}").into());
        }
        Ok(body)
    }

    async fn snapshot(&self) -> ProbeResult<DirectoryRootsSnapshot> {
        Ok(serde_json::from_value(
            self.ok("GET", "/v1/directory-roots", None).await?,
        )?)
    }

    async fn attach(
        &self,
        workspace: WorkspaceId,
        path: &Path,
        release_dormant: Option<DirectoryRootId>,
    ) -> ProbeResult<DirectoryRootsSnapshot> {
        let expected_revision = self.snapshot().await?.revision;
        let body = serde_json::to_value(AttachDirectory {
            workspace,
            path: DirectoryPath::from_path(path),
            expected_revision,
            release_dormant,
        })?;
        Ok(serde_json::from_value(
            self.ok("POST", "/v1/directory-roots", Some(body)).await?,
        )?)
    }

    async fn remove(&self, id: DirectoryRootId) -> ProbeResult<DirectoryRootsSnapshot> {
        let expected_revision = self.snapshot().await?.revision;
        let body = serde_json::to_value(RemoveDirectoryRoot {
            expected_revision,
            id,
        })?;
        Ok(serde_json::from_value(
            self.ok("POST", "/v1/directory-roots/remove", Some(body))
                .await?,
        )?)
    }

    async fn resolve(&self, path: &Path) -> ProbeResult<ResolvedDirectory> {
        let body = serde_json::to_value(ResolveDirectory {
            path: DirectoryPath::from_path(path),
        })?;
        Ok(serde_json::from_value(
            self.ok("POST", "/v1/directory-roots/resolve", Some(body))
                .await?,
        )?)
    }

    async fn trash(&self, workspace: WorkspaceId) -> ProbeResult {
        // No sessions exist in this fixture. This exercises the real scoped
        // Store lifecycle route, not the public operation's terminal shutdown.
        self.ok("DELETE", &format!("/v1/workspaces/{workspace}"), None)
            .await?;
        Ok(())
    }

    async fn restore(&self, workspace: WorkspaceId) -> ProbeResult {
        let base = format!("/v1/workspaces/{workspace}/lifecycle");
        let confirmation = self
            .ok(
                "POST",
                &format!("{base}/confirmation"),
                Some(json!({"action":"restore"})),
            )
            .await?;
        let outcome = self
            .ok(
                "POST",
                &base,
                Some(json!({"action":"restore", "confirmation":confirmation["confirmation"]})),
            )
            .await?;
        assert_eq!(outcome["mutation_applied"], true);
        Ok(())
    }

    async fn conflict(&self, uri: &str, body: Value) -> ProbeResult {
        let (status, _) = self
            .call(&self.first_party, "POST", uri, Some(body))
            .await?;
        assert_eq!(status, StatusCode::CONFLICT, "expected conflict for {uri}");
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

fn target(root: DirectoryRootId, relative: &str) -> Value {
    json!(DirectoryTarget {
        root,
        relative: DirectoryPath::from_path(Path::new(relative))
    })
}

fn binding(snapshot: &DirectoryRootsSnapshot, workspace: WorkspaceId) -> &DirectoryRootState {
    snapshot
        .roots
        .iter()
        .find(|row| row.root.workspace == workspace)
        .expect("workspace root")
}

fn passed(name: &str) {
    println!("{}", json!({"check":name, "status":"passed"}));
}

async fn denied_routes(host: &Host, root: &DirectoryRoot) -> ProbeResult {
    let requested = [
        READ_SCOPE,
        WRITE_SCOPE,
        "store.read_directory_roots",
        "store.edit_directory_roots",
        MANAGE_WORKSPACES_SCOPE,
    ]
    .map(str::to_owned);
    let (ordinary, _) =
        host.state
            .sessions
            .mint("directory acceptance ordinary", &requested, now_millis());
    let (default_vouched, _) = host.state.sessions.mint_admitted(
        "directory acceptance default vouched",
        &[],
        Admission::Vouched,
        now_millis(),
    );
    let snapshot = host.snapshot().await?;
    let removal = json!(RemoveDirectoryRoot {
        expected_revision: snapshot.revision,
        id: root.id
    });
    let attach = json!(AttachDirectory {
        workspace: root.workspace,
        path: root.path.clone(),
        expected_revision: snapshot.revision,
        release_dormant: None
    });
    let store_add = json!(AddDirectoryRoot {
        expected_revision: snapshot.revision,
        root: root.clone(),
        release_dormant: None
    });
    let remove_uri = format!("/v1/internal/directory-roots/{}/remove", root.id);
    let requests = [
        ("GET", "/v1/directory-roots", None),
        ("POST", "/v1/directory-roots", Some(attach)),
        ("POST", "/v1/directory-roots/remove", Some(removal.clone())),
        (
            "POST",
            "/v1/directory-roots/resolve",
            Some(json!(ResolveDirectory {
                path: root.path.clone()
            })),
        ),
        (
            "POST",
            "/v1/directory-roots/entries",
            Some(target(root.id, "")),
        ),
        (
            "POST",
            "/v1/directory-roots/read-file",
            Some(target(root.id, "notes.txt")),
        ),
        (
            "POST",
            "/v1/directory-roots/external-path",
            Some(target(root.id, "notes.txt")),
        ),
        ("GET", "/v1/internal/directory-roots", None),
        (
            "POST",
            "/v1/directory-roots/check-file",
            Some(target(root.id, "notes.txt")),
        ),
        (
            "POST",
            "/v1/directory-roots/save-file",
            Some(
                json!({"target":target(root.id, "notes.txt"),"expected_fingerprint":"untrusted","bytes":[120]}),
            ),
        ),
        (
            "POST",
            "/v1/directory-roots/copy-file",
            Some(json!({"target":target(root.id, "unauthorized.txt"),"bytes":[120]})),
        ),
        ("POST", "/v1/internal/directory-roots", Some(store_add)),
        ("POST", remove_uri.as_str(), Some(removal)),
    ];
    let before = host.port.counts();
    for token in [&ordinary, &default_vouched] {
        for (method, uri, body) in &requests {
            let (status, _) = host.call(token, method, uri, body.clone()).await?;
            assert_eq!(
                status,
                StatusCode::FORBIDDEN,
                "scope refusal for {method} {uri}"
            );
        }
    }
    assert_eq!(
        host.port.counts(),
        before,
        "denied calls must never reach native metadata or file I/O"
    );
    assert_eq!(
        host.snapshot().await?,
        snapshot,
        "denied mutations changed registry"
    );
    passed(&format!(
        "{} real HTTP scope refusals; zero native calls; unchanged registry",
        requests.len() * 2
    ));
    Ok(())
}

async fn journey(root: &Path) -> ProbeResult {
    let files = root.join("files");
    let attached = files.join("attached");
    let child = attached.join("sub");
    let other = files.join("other");
    fs::create_dir_all(&child)?;
    fs::create_dir(&other)?;
    fs::write(attached.join("notes.txt"), NOTES)?;
    fs::write(child.join("child.txt"), b"child fixture")?;
    fs::write(attached.join(".env"), b"excluded fixture")?;
    let store = root.join("store");
    let mut host = Host::open(&store)?;

    let profiles = host.ok("GET", "/v1/profiles", None).await?;
    assert_eq!(profiles, json!([]));
    assert!(host.snapshot().await?.roots.is_empty());
    for path in [&attached, &attached.join("notes.txt")] {
        assert!(host.resolve(path).await?.binding.is_none());
    }
    assert_eq!(
        &host.port.counts()[3..],
        &[0, 0, 0, 0, 0],
        "unknown roots must not enumerate or read files"
    );
    passed("empty profile catalog and unknown paths before attachment");

    let profile = host
        .ok(
            "POST",
            "/v1/profiles",
            Some(json!({"name":"Directory gateway probe"})),
        )
        .await?;
    let a = host
        .ok(
            "POST",
            "/v1/workspaces",
            Some(json!({"owner":profile["id"], "name":"First"})),
        )
        .await?;
    let b = host
        .ok(
            "POST",
            "/v1/workspaces",
            Some(json!({"owner":profile["id"], "name":"Second"})),
        )
        .await?;
    let a: WorkspaceId = serde_json::from_value(a["id"].clone())?;
    let b: WorkspaceId = serde_json::from_value(b["id"].clone())?;
    let snapshot = host.attach(a, &attached, None).await?;
    let a_root = binding(&snapshot, a).root.clone();
    assert_eq!(binding(&snapshot, a).status, DirectoryRootStatus::Active);
    denied_routes(&host, &a_root).await?;
    for (path, relative, is_directory) in [
        (&child, "sub", true),
        (&attached.join("notes.txt"), "notes.txt", false),
    ] {
        let resolved = host.resolve(path).await?;
        assert_eq!(resolved.binding.unwrap().root.id, a_root.id);
        assert_eq!(
            resolved.relative,
            DirectoryPath::from_path(Path::new(relative))
        );
        assert_eq!(resolved.is_directory, is_directory);
    }
    let listing: DirectoryListing = serde_json::from_value(
        host.ok(
            "POST",
            "/v1/directory-roots/entries",
            Some(target(a_root.id, "")),
        )
        .await?,
    )?;
    let mut names: Vec<_> = listing
        .entries
        .iter()
        .map(|entry| entry.name.as_str())
        .collect();
    names.sort_unstable();
    assert_eq!(names, ["notes.txt", "sub"]);
    let file: DirectoryFile = serde_json::from_value(
        host.ok(
            "POST",
            "/v1/directory-roots/read-file",
            Some(target(a_root.id, "notes.txt")),
        )
        .await?,
    )?;
    assert_eq!(file.bytes, NOTES);
    passed(
        "profile/workspace creation, attachment, known-path resolution, filtered entries and exact bytes",
    );

    let checked: DirectoryFile = serde_json::from_value(
        host.ok(
            "POST",
            "/v1/directory-roots/check-file",
            Some(target(a_root.id, "notes.txt")),
        )
        .await?,
    )?;
    assert_eq!(checked.bytes, file.bytes);
    assert_eq!(checked.fingerprint, file.fingerprint);
    let write = json!({"target":target(a_root.id, "notes.txt"), "expected_fingerprint":file.fingerprint, "bytes":b"edited through HTTP".to_vec()});
    let saved: DirectoryWriteResult = serde_json::from_value(
        host.ok("POST", "/v1/directory-roots/save-file", Some(write.clone()))
            .await?,
    )?;
    assert_eq!(saved.file.bytes, b"edited through HTTP");
    assert_eq!(fs::read(attached.join("notes.txt"))?, saved.file.bytes);
    host.conflict("/v1/directory-roots/save-file", write)
        .await?;
    let restored: DirectoryWriteResult = serde_json::from_value(host.ok(
        "POST", "/v1/directory-roots/save-file", Some(json!({"target":target(a_root.id, "notes.txt"), "expected_fingerprint":saved.file.fingerprint, "bytes":NOTES})),
    ).await?)?;
    assert_eq!(restored.file.bytes, NOTES);
    let copy = json!({"target":target(a_root.id, "http-copy.txt"), "bytes":NOTES});
    let copied: DirectoryWriteResult = serde_json::from_value(
        host.ok("POST", "/v1/directory-roots/copy-file", Some(copy.clone()))
            .await?,
    )?;
    assert_eq!(copied.file.bytes, NOTES);
    host.conflict("/v1/directory-roots/copy-file", copy).await?;
    passed("HTTP background check, guarded save/stale refusal and exclusive copy/collision");

    for path in [&attached, &child, &files] {
        host.conflict(
            "/v1/directory-roots",
            json!(AttachDirectory {
                workspace: b,
                path: DirectoryPath::from_path(path),
                expected_revision: snapshot.revision,
                release_dormant: None,
            }),
        )
        .await?;
    }
    host.conflict(
        "/v1/directory-roots",
        json!(AttachDirectory {
            workspace: b,
            path: DirectoryPath::from_path(&other),
            expected_revision: snapshot.revision - 1,
            release_dormant: None,
        }),
    )
    .await?;
    host.conflict(
        "/v1/directory-roots/remove",
        json!(RemoveDirectoryRoot {
            expected_revision: snapshot.revision - 1,
            id: a_root.id,
        }),
    )
    .await?;
    assert_eq!(host.snapshot().await?, snapshot);
    passed("exact/descendant/ancestor overlap and stale add/remove refusals");

    host.trash(a).await?;
    assert_eq!(
        binding(&host.snapshot().await?, a).status,
        DirectoryRootStatus::Dormant
    );
    let before = host.port.counts();
    for (uri, relative) in [
        ("/v1/directory-roots/entries", ""),
        ("/v1/directory-roots/read-file", "notes.txt"),
        ("/v1/directory-roots/check-file", "notes.txt"),
    ] {
        host.conflict(uri, target(a_root.id, relative)).await?;
    }
    host.conflict("/v1/directory-roots/save-file", json!({"target":target(a_root.id, "notes.txt"), "expected_fingerprint":restored.file.fingerprint, "bytes":NOTES})).await?;
    host.conflict(
        "/v1/directory-roots/copy-file",
        json!({"target":target(a_root.id, "dormant-copy.txt"), "bytes":NOTES}),
    )
    .await?;
    assert_eq!(host.port.counts(), before);
    host.restore(a).await?;
    assert_eq!(
        binding(&host.snapshot().await?, a).status,
        DirectoryRootStatus::Active
    );
    assert_eq!(binding(&host.snapshot().await?, a).root.id, a_root.id);
    passed("trash makes binding dormant before native access; confirmed restore retains identity");

    host.trash(a).await?;
    let snapshot = host.snapshot().await?;
    host.conflict(
        "/v1/directory-roots",
        json!(AttachDirectory {
            workspace: b,
            path: DirectoryPath::from_path(&attached),
            expected_revision: snapshot.revision,
            release_dormant: None,
        }),
    )
    .await?;
    let snapshot = host.attach(b, &attached, Some(a_root.id)).await?;
    assert!(snapshot.roots.iter().all(|row| row.root.id != a_root.id));
    let b_root = binding(&snapshot, b).root.id;
    host.restore(a).await?;
    assert!(
        host.snapshot()
            .await?
            .roots
            .iter()
            .all(|row| row.root.workspace != a)
    );
    host.remove(b_root).await?;
    passed("dormant ownership requires explicit release; restore never steals it back");

    let snapshot = host.attach(a, &child, None).await?;
    let child_root = binding(&snapshot, a).root.id;
    host.trash(a).await?;
    let snapshot = host.attach(b, &attached, None).await?;
    let parent_root = binding(&snapshot, b).root.id;
    host.restore(a).await?;
    let snapshot = host.snapshot().await?;
    assert_eq!(binding(&snapshot, a).status, DirectoryRootStatus::Blocked);
    assert_eq!(binding(&snapshot, b).status, DirectoryRootStatus::Active);
    assert_eq!(
        host.resolve(&child).await?.binding.unwrap().root.id,
        parent_root
    );
    let snapshot = host.remove(parent_root).await?;
    assert_eq!(binding(&snapshot, a).status, DirectoryRootStatus::Active);
    assert_eq!(
        host.resolve(&child).await?.binding.unwrap().root.id,
        child_root
    );
    passed(
        "restored descendant stays blocked; active ancestor resolves; removing blocker reactivates child",
    );

    let snapshot = host.attach(b, &other, None).await?;
    let persisted = serde_json::to_vec(&snapshot)?;
    let old_bearer = host.first_party.clone();
    host.stop()?;
    drop(host);
    let mut host = Host::open(&store)?;
    assert_eq!(serde_json::to_vec(&host.snapshot().await?)?, persisted);
    let (status, _) = host
        .call(&old_bearer, "GET", "/v1/directory-roots", None)
        .await?;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(fs::read(attached.join("notes.txt"))?, NOTES);
    passed(
        "clean Store restart preserves exact registry serialization and file bytes; old bearer rejected",
    );
    let unrelated = binding(&host.snapshot().await?, b).clone();
    let snapshot = host.remove(child_root).await?;
    assert_eq!(snapshot.roots.len(), 1);
    assert_eq!(binding(&snapshot, b), &unrelated);
    let other_root = binding(&snapshot, b).root.id;
    assert!(host.remove(other_root).await?.roots.is_empty());
    assert_eq!(fs::read(attached.join("notes.txt"))?, NOTES);
    assert_eq!(fs::read(child.join("child.txt"))?, b"child fixture");
    assert_eq!(fs::read(attached.join(".env"))?, b"excluded fixture");
    for path in [&files, &attached, &child, &other] {
        assert!(!path.join(".koru").exists());
    }
    host.stop()?;
    passed("removal preserves unrelated binding, exact files, and creates no .koru directory");
    Ok(())
}

#[tokio::main]
async fn main() -> ProbeResult {
    let mut args = std::env::args_os().skip(1);
    let root = args
        .next()
        .ok_or("pass one fresh absolute fixture directory")?;
    if args.next().is_some() {
        return Err("expected exactly one fixture directory".into());
    }
    let root = Path::new(&root);
    if !root.is_absolute() || root.exists() {
        return Err("fixture must be absolute and must not already exist".into());
    }
    fs::create_dir(root)?;
    let started = Instant::now();
    journey(root).await?;
    println!(
        "{}",
        json!({"status":"passed", "scope":"backend HTTP journey only", "elapsed_ms":started.elapsed().as_millis(), "fixtures":"retained", "ui_acceptance":"pending"})
    );
    Ok(())
}
