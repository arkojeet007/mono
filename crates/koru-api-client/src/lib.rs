// SPDX-License-Identifier: MPL-2.0

//! The one public client boundary used by Koru products.
//!
//! Store's mature wire client remains an implementation detail. Callers enter
//! Store through [`Client::store`] and AI through [`Client::ai`]; both use the
//! same discovered gateway endpoint and renewable bearer authority.

use std::io::Write;
#[cfg(feature = "ai")]
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

use bytes::Bytes;
#[cfg(feature = "ai")]
use koru_ai_core::{
    AiProviderId, ChatId, DocumentExportId, InferenceAttemptId, MessageId, ToolInvocationId,
};
#[cfg(feature = "ai")]
use koru_ai_wire::{
    AiSearchRequest, AiSearchResponse, AttemptResponse, BranchChatRequest, BranchChatResponse,
    CancelAttemptResponse, CancelModelPullResponse, ChatToolPolicyResponse, ChatTranscript,
    ClearHistoryResponse, ClearUsageResponse, CreateChatRequest, CreateChatResponse,
    DeleteChatResponse, ExportChatRequest, ExportChatResponse, Failure as AiFailure,
    FeedbackRequest, FeedbackResponse, ListChatsToolRequest, ListChatsToolResponse, ModelPullEvent,
    OllamaSettingsView, OpenAiSettingsView, ProviderSettingsResponse, ProviderValidationResponse,
    PullOllamaModelAccepted, PullOllamaModelRequest, ReadChatToolRequest, ReadChatToolResponse,
    RetryTurnRequest, SearchChatsToolRequest, SearchChatsToolResponse, SelectProviderRequest,
    SendTurnAccepted, SendTurnRequest, StreamEvent, ToolDecisionResponse, UpdateChatModelRequest,
    UpdateChatModelResponse, UpdateChatPrivacyRequest, UpdateChatPrivacyResponse,
    UpdateChatToolPolicyRequest, UpdateOllamaSettingsRequest, UpdateOpenAiSettingsRequest,
    UsageResponse,
};

#[cfg(feature = "ai")]
pub use koru_ai_core::bots::{
    CREATE_ROOM_CAPABILITY, HISTORY_CAPABILITY, IMPORTANCE_CAPABILITY, QUEUE_CAPABILITY,
    SCOPE_CAPABILITY, THREADS_CAPABILITY, queue, threads,
};
#[cfg(feature = "ai")]
pub use koru_ai_wire::{bot_routines, bot_threads};
use koru_store_core::errors::{Code, Error, Result};

pub use koru_api_wire::{BOTS_METRICS_CAPABILITY, GatewayStatus, WorkspaceLifecycleAction};
#[cfg(feature = "ai")]
pub use koru_api_wire::{
    FederatedSearchHit, FederatedSearchPage, FederatedSearchRequest, FederatedSearchResponse,
    SearchSource, SearchSourceState, SearchSourceStatus,
    recents::{RecentItem, RecentKind, RecordRecent},
};
pub mod events;
pub mod grants;
pub use events::{
    CatalogChange, CatalogFlags, CatalogWatch, Cursor, EventsClient, Filter, Receipt, Subscription,
    catalog_change,
};
pub mod mini_app_pins;
pub mod settings;
pub use settings::link::{
    ConfirmedFailure, ConfirmedOutcome, ConfirmedWrite, GlobalLink, LINK_SCOPES, PatchReply,
    SectionLink, TerminalLink,
};
pub use settings::{
    Pending, SectionFlags, SettingsApiFailure, SettingsClient, SettingsError, SettingsResult,
    SettingsWatch, Timeout, section_changed,
};
pub mod sessions;
pub use sessions::{
    SessionApiFailure, SessionFailureCode, SessionSubscription, SessionsClient, SessionsError,
    SessionsResult,
};
pub mod artifacts;
pub use artifacts::{ArtifactsClient, ArtifactsResult};
#[cfg(feature = "delegate")]
pub mod runs;
#[cfg(feature = "delegate")]
pub use runs::{RunSubscription, RunsClient, RunsResult};
#[cfg(feature = "delegate")]
pub mod schedules;
#[cfg(feature = "delegate")]
pub use schedules::{ScheduleSubscription, SchedulesClient, SchedulesResult};
pub mod catalog;
pub mod directory_roots;
pub use catalog::{
    CatalogClient, WORKSPACE_IN_USE, WorkspaceApiFailure, WorkspaceError, WorkspaceResult,
};

/// The scope that gates archive, soft-delete and restore.
///
/// **In neither the default nor the allowed set.** Naming it is not enough; a
/// caller must also be vouched for by the Agent, which vouches only for the
/// Koru app of its own installation — see
/// [`Client::connect_first_party`]. Spelled again in `koru-api-gateway-core`,
/// which this crate deliberately does not link;
/// `the_destructive_scope_literals_agree` pins the two copies together.
pub const WORKSPACE_DESTROY_SCOPE: &str = "workspace.destroy";

/// The scope that gates moving a workspace to another profile.
///
/// **In neither set either, and deliberately not the same scope as
/// [`WORKSPACE_DESTROY_SCOPE`].** A move destroys nothing, and a window vouched
/// for so a person can empty a workspace is not thereby a window that may hand
/// their work to a different persona. Both take the Agent's vouching; a caller
/// names whichever it needs. Spelled again in `koru-api-gateway-core`, which
/// this crate deliberately does not link;
/// `the_migration_scope_literals_agree` pins the two copies together.
pub const WORKSPACE_MIGRATE_SCOPE: &str = "workspace.migrate";

/// Explicit lifecycle authority. Ordinary API clients intentionally omit it.
/// Spelled again in `koru-api-gateway-core` — this crate deliberately does
/// not link it; `the_control_scope_literals_agree` in the gateway's tests
/// pins the two copies together.
pub const CONTROL_SCOPE: &str = "gateway.control";

/// Reading the event journal and its stream.
///
/// An ordinary scope, in the gateway's default set — but **naming any scope
/// filters rather than adds**, so a caller that asks for `settings.write` and
/// wants to hear a change fact has to name this one too. It was a bare literal
/// at every such call site until SP-6b needed a third. Spelled again in
/// `koru-api-gateway-core`, which this crate deliberately does not link;
/// `the_events_read_scope_literals_agree` pins the copies, the way
/// [`CONTROL_SCOPE`]'s are pinned.
pub const EVENTS_READ_SCOPE: &str = "events.read";

pub use koru_store_client::ImportingDocument;
pub use koru_store_client::{
    Ack, BatchId, Connection, CreateProfileWithWorkspace, Created, CreatedProfile, DeletedProfile,
    DeletedProfileListing, DeletionId, Discovery, DocumentOutline, EnsureLiveWorkspace,
    EnsuredWorkspace, Event, Failure, FirstWorkspace, ImportQuery, LocalProfileRemoval,
    LocalProfileRestoration, ManifestRef, Navigation, NewDocument, NewProfile, NewWorkspace,
    OutlineHeading, ProfileAccountBindingOutcome, ProfileAccountClearOutcome, ProfileAppearance,
    ProfileDeletionBatch, ProfileDeletionPreview, ProfileLifecycleInventory,
    ProfileLifecycleInventoryItem, ProfileRestoreOutcome, ProvisionAccountProfile, ReadRequestKind,
    ReadRequested, ReadingAnswer, ReadingOffers, ReadingPage, RecentQuery, RenameProfile,
    RenameWorkspace, SearchFacets, SearchHit, SearchPage, SearchQuery, SearchRequest,
    SearchResponse, Status, Stopping, UnassignedReason, UnassignedWorkspace, WorkspaceAppearance,
    WorkspaceAuthority, WorkspaceAuthorityState, WorkspaceAvailabilityIssue,
};
pub use koru_store_client::{debug, store_session_debug, sync, sync_debug};

#[derive(Clone)]
pub struct Client {
    store: koru_store_client::Client,
    capabilities: Vec<String>,
    gateway: Option<Arc<GatewaySession>>,
    http: Option<reqwest::blocking::Client>,
    #[cfg_attr(not(feature = "ai"), allow(dead_code))]
    stream_http: Option<reqwest::blocking::Client>,
}

type GatewayRenewal = Arc<dyn Fn() -> Result<koru_api_discovery::GatewayHello> + Send + Sync>;

/// A renewal that gives up by the deadline it is given: the handshake's waits
/// are cut to what remains of it. Only [`Client::connect_by`] has one.
type GatewayRenewalBy =
    Arc<dyn Fn(std::time::Instant) -> Result<koru_api_discovery::GatewayHello> + Send + Sync>;

struct GatewaySession {
    current: RwLock<koru_api_discovery::GatewayHello>,
    refresh_gate: Mutex<()>,
    renewal: Option<GatewayRenewal>,
    renewal_by: Option<GatewayRenewalBy>,
}

impl GatewaySession {
    fn current(&self) -> Result<koru_api_discovery::GatewayHello> {
        let refresh_at = {
            let current = self.current.read().expect("gateway session");
            let now = now_millis();
            let lifetime = current.session.expires_at_millis.saturating_sub(now).max(0);
            current
                .session
                .expires_at_millis
                .saturating_sub((lifetime / 10).min(5 * 60 * 1_000))
        };
        if self.renewal.is_some() && now_millis() >= refresh_at {
            self.refresh("expiring")
        } else {
            Ok(self.current.read().expect("gateway session").clone())
        }
    }

    fn refresh(&self, _reason: &'static str) -> Result<koru_api_discovery::GatewayHello> {
        let _gate = self
            .refresh_gate
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        self.refresh_locked()
    }

    fn refresh_after_rejection(&self, rejected: &str) -> Result<koru_api_discovery::GatewayHello> {
        let _gate = self
            .refresh_gate
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if self
            .current
            .read()
            .expect("gateway session")
            .session
            .expose()
            != rejected
        {
            return Ok(self.current.read().expect("gateway session").clone());
        }
        self.refresh_locked()
    }

    /// Renew within `deadline`, or fail by then. Without a bounded renewal
    /// there is nothing to ask within a budget, and that is the answer.
    fn refresh_by(&self, deadline: std::time::Instant) -> Result<koru_api_discovery::GatewayHello> {
        let renewal_by = self.renewal_by.as_ref().ok_or_else(|| {
            Error::new(
                Code::StorageFailed,
                "the gateway session cannot be renewed within a deadline",
            )
        })?;
        let _gate = self
            .refresh_gate
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let renewed = renewal_by(deadline)?;
        *self.current.write().expect("gateway session") = renewed.clone();
        Ok(renewed)
    }

    fn refresh_locked(&self) -> Result<koru_api_discovery::GatewayHello> {
        let renewal = self.renewal.as_ref().ok_or_else(|| {
            Error::new(Code::StorageFailed, "the gateway session cannot be renewed")
        })?;
        let renewed = renewal()?;
        *self.current.write().expect("gateway session") = renewed.clone();
        Ok(renewed)
    }
}

/// A process-wide HTTP adapter, built on first use and cloned after.
///
/// **One per timeout policy for the whole process, and a failure is an
/// answer.** Each blocking `reqwest` client owns a thread and an event loop,
/// which costs file descriptors before any connection is open. Built once per
/// [`Client`], a window's readers and workers spent a macOS app's 256
/// descriptors on adapters alone, and the constructor then *panicked* with
/// `Too many open files` on whichever thread asked next: an import worker
/// died that way and left its progress notice up for good. A clone shares the
/// thread, the event loop and the pool. The bearer is a header on each
/// request, so no session is shared by sharing the adapter.
///
/// A build that fails is returned as [`Code::StoreUnreachable`] and is not
/// remembered, so the next caller tries again instead of inheriting it.
fn shared_adapter(
    slot: &'static OnceLock<reqwest::blocking::Client>,
    what: &str,
    build: impl FnOnce() -> reqwest::Result<reqwest::blocking::Client>,
) -> Result<reqwest::blocking::Client> {
    if let Some(shared) = slot.get() {
        return Ok(shared.clone());
    }
    let built = build().map_err(|error| {
        Error::new(
            Code::StoreUnreachable,
            format!("could not build the {what}: {}", error_chain(&error)),
        )
    })?;
    Ok(slot.get_or_init(|| built).clone())
}

/// An error with every cause behind it. `reqwest`'s builder error prints as
/// `builder error` and keeps the reason that matters, the operating system's,
/// one `source()` down.
fn error_chain(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        source = cause.source();
    }
    text
}

fn http_client() -> Result<reqwest::blocking::Client> {
    static SHARED: OnceLock<reqwest::blocking::Client> = OnceLock::new();
    shared_adapter(&SHARED, "gateway HTTP client", || {
        reqwest::blocking::Client::builder()
            .connect_timeout(std::time::Duration::from_secs(5))
            .timeout(std::time::Duration::from_secs(30))
            .build()
    })
}

fn stream_http_client() -> Result<reqwest::blocking::Client> {
    // **An explicit read limit.** A blocking client left unset reads with a
    // 30 s default, and an agent can be silent longer than that while it
    // thinks or waits on a permission: the stream was cut and the window said
    // *Connection interrupted*. The gateway now sends a keep-alive comment
    // every 15 s, so 60 s of nothing at all means the connection is gone.
    static SHARED: OnceLock<reqwest::blocking::Client> = OnceLock::new();
    shared_adapter(&SHARED, "gateway stream client", || {
        reqwest::blocking::Client::builder()
            .connect_timeout(std::time::Duration::from_secs(5))
            .timeout(std::time::Duration::from_secs(60))
            .build()
    })
}

impl Client {
    /// Explicit endpoint construction is retained for hermetic Store adapter
    /// tests. Shipping callers use gateway discovery through `open`/`open_at`.
    pub fn new(discovery: Discovery) -> Self {
        Self {
            store: koru_store_client::Client::new(discovery),
            capabilities: vec!["store".into(), "ai-disabled".into()],
            gateway: None,
            http: None,
            stream_http: None,
        }
    }

    /// Explicit endpoint plus boundary-owned renewal for embedded/test hosts.
    pub fn new_with_renewal(discovery: Discovery, renewal: koru_store_client::Renewal) -> Self {
        Self {
            store: koru_store_client::Client::with_renewal(discovery, renewal),
            capabilities: vec!["store".into(), "ai-disabled".into()],
            gateway: None,
            http: None,
            stream_http: None,
        }
    }

    pub fn open(segment: &str) -> Result<Self> {
        Self::connect(segment)
    }

    pub fn open_with_scopes(segment: &str, scopes: &[&str]) -> Result<Self> {
        Self::connect_with_scopes(segment, scopes)
    }

    pub fn open_at(segment: &str, root: impl AsRef<Path>) -> Result<Self> {
        Self::connect_at(segment, root)
    }

    pub fn open_at_with_scopes(
        segment: &str,
        root: impl AsRef<Path>,
        scopes: &[&str],
    ) -> Result<Self> {
        Self::connect_at_with_scopes(segment, root, scopes)
    }

    pub fn ensure(segment: &str) -> Result<Self> {
        Self::ensure_with_scopes(segment, &[])
    }

    pub fn ensure_with_scopes(segment: &str, scopes: &[&str]) -> Result<Self> {
        if let Ok(client) = Self::connect_with_scopes(segment, scopes) {
            return Ok(client);
        }
        ensure_gateway_with_agent(segment)?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            match Self::connect_with_scopes(segment, scopes) {
                Ok(client) => return Ok(client),
                Err(error) if std::time::Instant::now() >= deadline => return Err(error),
                Err(_) => std::thread::sleep(std::time::Duration::from_millis(25)),
            }
        }
    }

    /// [`Self::ensure`] **for one root, by one deadline** (the web
    /// clipper's cold start, TECHNICAL R11 and D41).
    ///
    /// Connects to the gateway of `root` (the channel's own with `None`). If
    /// nothing answers, it asks that root's Agent for the gateway, starting
    /// the Agent beside this build with `--root <root>` when it is not
    /// running, and connects again. **One deadline covers all of it:**
    /// connecting, starting, the Agent's greeting, its readiness and the
    /// gateway, each wait cut to what remains. The Agent is found by the
    /// Agent's own endpoint rule (`for_service_channel_root` for an explicit
    /// root), never the Store's.
    pub fn ensure_by(
        segment: &str,
        root: Option<&Path>,
        deadline: std::time::Instant,
    ) -> Result<Self> {
        Self::ensure_by_starting(segment, root, deadline, || spawn_agent_at(root))
    }

    /// [`Self::ensure_by`], with `start` in place of starting the Agent
    /// beside this build: for tests, which must never start a real one.
    pub fn ensure_by_starting(
        segment: &str,
        root: Option<&Path>,
        deadline: std::time::Instant,
        start: impl FnOnce() -> Result<()>,
    ) -> Result<Self> {
        match Self::connect_by(segment, root, &[], deadline) {
            Ok(client) => return Ok(client),
            // The gateway answered and refused: starting anything changes
            // nothing.
            Err(error) if error.code == Code::ApiVersionUnsupported => return Err(error),
            Err(_) => {}
        }
        ensure_gateway_by(segment, root, deadline, start)?;
        loop {
            match Self::connect_by(segment, root, &[], deadline) {
                Ok(client) => return Ok(client),
                Err(error) if error.code == Code::ApiVersionUnsupported => return Err(error),
                Err(error) => {
                    let left = deadline.saturating_duration_since(std::time::Instant::now());
                    if left.is_zero() {
                        return Err(error);
                    }
                    std::thread::sleep(left.min(ENSURE_POLL));
                }
            }
        }
    }

    pub fn connect(segment: &str) -> Result<Self> {
        Self::connect_with_scopes(segment, &[])
    }

    pub fn connect_with_scopes(segment: &str, scopes: &[&str]) -> Result<Self> {
        let scopes = scopes
            .iter()
            .map(|scope| (*scope).to_owned())
            .collect::<Vec<_>>();
        let hello = identity(segment, scopes.clone());
        let found = koru_api_discovery::connect(segment, &hello).map_err(discovery_error)?;
        let segment = segment.to_owned();
        Self::from_gateway_with_renewal(
            found,
            Arc::new(move || discover_gateway(&segment, None, &scopes)),
        )
    }

    pub fn connect_at(segment: &str, root: impl AsRef<Path>) -> Result<Self> {
        Self::connect_at_with_scopes(segment, root, &[])
    }

    pub fn connect_at_with_scopes(
        segment: &str,
        root: impl AsRef<Path>,
        scopes: &[&str],
    ) -> Result<Self> {
        let root = root.as_ref().to_path_buf();
        let scopes = scopes
            .iter()
            .map(|scope| (*scope).to_owned())
            .collect::<Vec<_>>();
        let hello = identity(segment, scopes.clone());
        let found =
            koru_api_discovery::connect_at(segment, &root, &hello).map_err(discovery_error)?;
        let segment = segment.to_owned();
        Self::from_gateway_with_renewal(
            found,
            Arc::new(move || discover_gateway(&segment, Some(&root), &scopes)),
        )
    }

    /// Connect to the gateway of `root` (or of the channel's own, with
    /// `None`), **giving up by `deadline`**: the handshake's waits are cut to
    /// what remains of it (`koru_api_discovery::connect_to_by`), so a gateway
    /// that accepts and then stalls costs the caller its budget and no more.
    /// For a caller that has promised an answer by a time, such as the web
    /// clipper's helper (TECHNICAL R11). Renewal later reconnects with the
    /// ordinary bound.
    pub fn connect_by(
        segment: &str,
        root: Option<&Path>,
        scopes: &[&str],
        deadline: std::time::Instant,
    ) -> Result<Self> {
        let root = root.map(Path::to_path_buf);
        let scopes = scopes
            .iter()
            .map(|scope| (*scope).to_owned())
            .collect::<Vec<_>>();
        let hello = identity(segment, scopes.clone());
        let found = match &root {
            Some(root) => koru_api_discovery::connect_at_by(segment, root, &hello, deadline),
            None => koru_api_discovery::gateway_endpoint(segment).and_then(|endpoint| {
                koru_api_discovery::connect_to_by(&endpoint, &hello, deadline)
            }),
        }
        .map_err(discovery_error)?;
        let segment = segment.to_owned();
        let (by_segment, by_root, by_scopes) = (segment.clone(), root.clone(), scopes.clone());
        Self::build(
            found,
            Some(Arc::new(move || {
                discover_gateway(&segment, root.as_ref(), &scopes)
            })),
            Some(Arc::new(move |deadline| {
                discover_gateway_by(&by_segment, by_root.as_ref(), &by_scopes, deadline)
            })),
        )
    }

    /// **Connect as a Koru window the Agent vouches for, carrying a grant.**
    ///
    /// The one constructor that can come back holding
    /// [`WORKSPACE_DESTROY_SCOPE`]. Three things happen in order, and the order
    /// is the whole of it:
    ///
    /// 1. this process asks the Agent to vouch for it ([`grants::request`]).
    ///    The Agent answers only for a connection whose **transport-read** pid
    ///    is running the `koru` beside it, so a caller cannot ask on somebody
    ///    else's behalf and this call has to be made from the process that
    ///    wants the scope;
    /// 2. the grant travels in this session's hello and is spent by being
    ///    validated, so a token that leaks afterwards is worthless;
    /// 3. the gateway asks the Agent about it only because the hello also names
    ///    a scope that needs vouching — every other hello is admitted exactly
    ///    as it was.
    ///
    /// **No Agent is an answer, not a failure.** A grant is meaningful only
    /// from a running Agent of this installation, so when there is none, or it
    /// refuses — a standalone run, a `koru` from another installation than the
    /// Agent's — this connects without one and comes back holding the ordinary
    /// scopes.
    /// The caller finds out by asking what it got: the surface renders its
    /// destructive rows disabled with a reason rather than pretending they will
    /// work. Failing the whole connection would mean a window that cannot be
    /// vouched for cannot open at all, which is a much worse answer than a
    /// window that cannot archive.
    ///
    /// **Renewal asks again.** A grant is single-use, so the refresh closure
    /// requests a fresh one; a session that renewed with the spent token would
    /// silently lose the scope on the first reconnection.
    pub fn connect_first_party(segment: &str, scopes: &[&str]) -> Result<Self> {
        Self::connect_first_party_inner(segment, None, scopes)
    }

    /// [`Self::connect_first_party`] against a rooted installation.
    ///
    /// A rooted product must reach its own rooted Agent, or a
    /// rehearsal would be asking somebody's real installation to vouch for it.
    pub fn connect_at_first_party(
        segment: &str,
        root: impl AsRef<Path>,
        scopes: &[&str],
    ) -> Result<Self> {
        Self::connect_first_party_inner(segment, Some(root.as_ref().to_path_buf()), scopes)
    }

    fn connect_first_party_inner(
        segment: &str,
        root: Option<std::path::PathBuf>,
        scopes: &[&str],
    ) -> Result<Self> {
        let scopes = scopes
            .iter()
            .map(|scope| (*scope).to_owned())
            .collect::<Vec<_>>();
        let hello = first_party_identity(segment, root.as_deref(), scopes.clone());
        let found = match &root {
            Some(root) => koru_api_discovery::connect_at(segment, root, &hello),
            None => koru_api_discovery::connect(segment, &hello),
        }
        .map_err(discovery_error)?;
        let segment = segment.to_owned();
        Self::from_gateway_with_renewal(
            found,
            Arc::new(move || {
                // A fresh grant per renewal: the last one was spent at
                // admission, and presenting it again would be presenting
                // nothing.
                let hello = first_party_identity(&segment, root.as_deref(), scopes.clone());
                let found = match &root {
                    Some(root) => koru_api_discovery::connect_at(&segment, root, &hello),
                    None => koru_api_discovery::connect(&segment, &hello),
                }
                .map_err(discovery_error)?;
                Ok(found)
            }),
        )
    }

    pub fn from_gateway(gateway: koru_api_discovery::GatewayHello) -> Result<Self> {
        Self::build(gateway, None, None)
    }

    fn from_gateway_with_renewal(
        gateway: koru_api_discovery::GatewayHello,
        renewal: GatewayRenewal,
    ) -> Result<Self> {
        Self::build(gateway, Some(renewal), None)
    }

    fn build(
        gateway: koru_api_discovery::GatewayHello,
        renewal: Option<GatewayRenewal>,
        renewal_by: Option<GatewayRenewalBy>,
    ) -> Result<Self> {
        let discovery = store_discovery(&gateway)?;
        let capabilities = gateway.capabilities.clone();
        let gateway = Arc::new(GatewaySession {
            current: RwLock::new(gateway),
            refresh_gate: Mutex::new(()),
            renewal,
            renewal_by,
        });
        // Before the Store adapter, so a process that cannot build one comes
        // back with an error here; the Store adapter's own build has no error
        // path and would panic on the same condition.
        let http = http_client()?;
        let stream_http = stream_http_client()?;
        let store = match gateway.renewal.is_some() {
            true => {
                let session = Arc::clone(&gateway);
                koru_store_client::Client::with_renewal(
                    discovery,
                    Arc::new(move || store_discovery(&session.refresh("store")?)),
                )
            }
            false => koru_store_client::Client::new(discovery),
        };
        Ok(Self {
            store,
            capabilities,
            gateway: Some(gateway),
            http: Some(http),
            stream_http: Some(stream_http),
        })
    }

    /// **The batch import, sent at most once, to `pin.port`, by
    /// `pin.deadline`** (web clipper, TECHNICAL §10, *One publication a
    /// helper, to one Store*). A credential that is due, or rejected, is
    /// renewed within the same deadline; only a client from
    /// [`Self::connect_by`] can do that, and any other sends with what it
    /// holds and answers a rejection as it comes.
    pub fn import_documents_once(
        &self,
        workspace: koru_store_core::ids::WorkspaceId,
        body: &koru_store_client::ImportDocuments,
        pin: koru_store_client::Pin,
    ) -> std::result::Result<koru_store_client::ImportedDocuments, koru_store_client::OnceError>
    {
        let session = self
            .gateway
            .as_ref()
            .filter(|session| session.renewal_by.is_some());
        let renew = |deadline| store_discovery(&session.expect("checked").refresh_by(deadline)?);
        let renew_by: Option<koru_store_client::RenewBy<'_>> = match session {
            Some(_) => Some(&renew),
            None => None,
        };
        self.store
            .import_documents_once(workspace, body, pin, renew_by)
    }

    /// **One listed page to Trash, sent at most once, to `pin.port`, by
    /// `pin.deadline`** (web clipper Undo, TECHNICAL §10 "Trash"), with the
    /// same renewal as [`Self::import_documents_once`].
    pub fn trash_document_once(
        &self,
        workspace: koru_store_core::ids::WorkspaceId,
        document: koru_store_core::ids::DocumentId,
        pin: koru_store_client::Pin,
    ) -> std::result::Result<(), koru_store_client::OnceError> {
        let session = self
            .gateway
            .as_ref()
            .filter(|session| session.renewal_by.is_some());
        let renew = |deadline| store_discovery(&session.expect("checked").refresh_by(deadline)?);
        let renew_by: Option<koru_store_client::RenewBy<'_>> = match session {
            Some(_) => Some(&renew),
            None => None,
        };
        self.store
            .trash_document_once(workspace, document, pin, renew_by)
    }

    pub fn store(&self) -> StoreClient<'_> {
        StoreClient { client: self }
    }

    #[cfg(feature = "ai")]
    pub fn ai(&self) -> AiClient<'_> {
        AiClient { client: self }
    }

    /// The delegated-runs namespace: `client.runs().create(..)`, `.run(..)`,
    /// `.stream(..)`. Capability-gated like [`Client::artifacts`].
    #[cfg(feature = "delegate")]
    pub fn runs(&self) -> RunsClient<'_> {
        RunsClient { client: self }
    }

    /// Scheduled delegated work: create/list plus content-free invalidation.
    #[cfg(feature = "delegate")]
    pub fn schedules(&self) -> SchedulesClient<'_> {
        SchedulesClient { client: self }
    }

    /// The events namespace: `client.events().send(..)`, `.read(..)`,
    /// `.on(..)`. Capability-gated like [`Client::ai`].
    pub fn events(&self) -> EventsClient<'_> {
        EventsClient { client: self }
    }

    /// Public rooted process sessions. This namespace shares Gateway
    /// discovery, credentials, renewal, and the one-safe-retry engine with
    /// Store and Events while keeping session failures typed.
    pub fn sessions(&self) -> SessionsClient<'_> {
        SessionsClient { client: self }
    }

    /// The typed settings namespace: `client.settings().global()`,
    /// `.patch_terminal(..)`, `.global_when_ready()`.
    ///
    /// **Not capability-gated.** The settings authority is not a worker that
    /// may fail to spawn — it is a file reader that the Gateway either has
    /// paths for or does not, and its routes say `capability_unavailable`
    /// themselves when it does not. A capability string here would be a second
    /// place for the same answer to be wrong.
    pub fn settings(&self) -> SettingsClient<'_> {
        SettingsClient { client: self }
    }

    /// The typed catalog namespace: `client.catalog().workspaces()`,
    /// `.confirmation(..)`, `.lifecycle(..)`.
    ///
    /// **Named for the catalog rather than for workspaces**, because
    /// `Client` dereferences to the Store client and that one already answers
    /// `workspaces()` — a second inherent method of the same name would
    /// silently shadow it at every call site in the workspace. `catalog` is
    /// also the word the event vocabulary already uses for exactly this pair of
    /// lists ([`CatalogChange`]).
    ///
    /// **Not capability-gated.** The catalog is the Store's and the operation
    /// is the gateway's own; both answer for themselves when they cannot —
    /// `capability_unavailable` from a gateway nobody supervises, which is a
    /// truer answer than a missing capability string, because the routes exist
    /// and it is the bridge behind them that does not.
    /// The Artifact Store: families, immutable versions, provenance. Bytes
    /// go in through `store().put_blob` and come back through
    /// `artifacts().content`.
    pub fn artifacts(&self) -> ArtifactsClient<'_> {
        ArtifactsClient { client: self }
    }

    pub fn catalog(&self) -> CatalogClient<'_> {
        CatalogClient { client: self }
    }

    pub fn capabilities(&self) -> &[String] {
        &self.capabilities
    }

    #[cfg(feature = "ai")]
    pub fn search(&self, request: &FederatedSearchRequest) -> Result<FederatedSearchResponse> {
        if self.gateway.is_none() {
            let response = self.store.search(&SearchRequest {
                query: request.query.clone(),
                include_facets: request.include_facets,
                recent_queries: request.recent_queries,
            })?;
            return Ok(FederatedSearchResponse {
                page: FederatedSearchPage {
                    hits: response
                        .page
                        .hits
                        .into_iter()
                        .map(|hit| FederatedSearchHit::Store { hit })
                        .collect(),
                    next_cursor: response.page.next_offset.map(|offset| offset.to_string()),
                    updating_workspaces: response.page.updating_workspaces,
                    request_seq: response.page.request_seq,
                    corrected_query: response.page.corrected_query,
                    reading: response.page.reading,
                },
                facets: response.facets,
                recent_queries: response.recent_queries,
                sources: vec![SearchSourceStatus {
                    source: SearchSource::Store,
                    state: SearchSourceState::Complete,
                    error_code: None,
                }],
                // The list is the gateway's. A bare Store has none.
                recents: None,
                recents_cleared_at_ms: None,
            });
        }
        self.gateway_json("/v1/search", request)
    }

    /// Put something the person just opened at the top of this device's recent
    /// list. Read it back through [`search`](Self::search) with
    /// `include_recents`.
    #[cfg(feature = "ai")]
    pub fn record_recent(
        &self,
        opened: &koru_api_wire::recents::RecordRecent,
    ) -> Result<koru_api_wire::recents::RecordedRecent> {
        self.gateway_json("/v1/recents", opened)
    }

    /// Forget everything `profile` opened on this device, in every one of its
    /// workspaces. Answers the new clear token.
    #[cfg(feature = "ai")]
    pub fn clear_recents(
        &self,
        profile: koru_ai_core::ProfileId,
    ) -> Result<koru_api_wire::recents::ClearedRecents> {
        let body = serde_json::to_vec(&koru_api_wire::recents::ClearRecents {
            profile_id: profile,
        })
        .map(Bytes::from)
        .map_err(|_| {
            Error::new(
                Code::InvalidRequest,
                "The gateway request could not be encoded.",
            )
        })?;
        self.gateway_request_json(reqwest::Method::DELETE, "/v1/recents", Some(body))
    }

    fn gateway_json<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        request: &impl serde::Serialize,
    ) -> Result<T> {
        let body = serde_json::to_vec(request).map(Bytes::from).map_err(|_| {
            Error::new(
                Code::SearchUnavailable,
                "The gateway request could not be encoded.",
            )
        })?;
        self.gateway_request_json(reqwest::Method::POST, path, Some(body))
    }

    fn gateway_get<T: serde::de::DeserializeOwned>(&self, path: &str) -> Result<T> {
        self.gateway_request_json(reqwest::Method::GET, path, None)
    }

    fn gateway_request_json<T: serde::de::DeserializeOwned>(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<Bytes>,
    ) -> Result<T> {
        self.gateway_request(method, path, body, StatusProbe::None)
    }

    /// Opt in only while a surface displaying assignment summaries is visible.
    #[cfg(feature = "ai")]
    pub fn assignment_status(&self) -> Result<Option<(String, u64)>> {
        let status = self.assignment_gateway_status()?;
        Ok(status.engine_boot.zip(status.assign_summary_rev))
    }

    /// Read the engine's live capabilities alongside its revision in one
    /// background request. An older gateway still serves ordinary commands.
    #[cfg(feature = "ai")]
    pub fn assignment_gateway_status(&self) -> Result<GatewayStatus> {
        self.gateway_request(
            reqwest::Method::GET,
            "/v1/status",
            None,
            StatusProbe::Assignments,
        )
    }

    /// Checks workspace access even when neither revision has moved.
    /// Call from the background worker for the visible Metrics tab.
    #[cfg(feature = "ai")]
    pub fn metrics_status(&self, workspace: koru_ai_core::WorkspaceId) -> Result<GatewayStatus> {
        self.gateway_request(
            reqwest::Method::GET,
            "/v1/status",
            None,
            StatusProbe::Metrics(workspace),
        )
    }

    fn gateway_request<T: serde::de::DeserializeOwned>(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<Bytes>,
        probe: StatusProbe,
    ) -> Result<T> {
        let session = self.gateway.as_ref().ok_or_else(|| {
            Error::new(
                Code::StoreUnreachable,
                "This client was not created from a Koru API gateway session.",
            )
        })?;
        let current = session.current()?;
        let http = self
            .http
            .as_ref()
            .expect("a gateway session owns its HTTP adapters");
        let send = |current: &koru_api_discovery::GatewayHello| {
            let mut request = http
                .request(method.clone(), format!("{}{}", current.api_endpoint, path))
                .bearer_auth(current.session.expose());
            request = match probe {
                StatusProbe::None => request,
                #[cfg(feature = "ai")]
                StatusProbe::Assignments => request.header("X-Koru-Assignment-Status", "1"),
                #[cfg(feature = "ai")]
                StatusProbe::Metrics(workspace) => request
                    .header(koru_api_wire::METRICS_STATUS_HEADER, "1")
                    .header(
                        koru_api_wire::METRICS_WORKSPACE_HEADER,
                        workspace.as_uuid().to_string(),
                    ),
            };
            if let Some(body) = &body {
                request = request
                    .header(reqwest::header::CONTENT_TYPE, "application/json")
                    .body(body.clone());
            }
            request.send()
        };
        let response = match send(&current) {
            Ok(response) if response.status() == reqwest::StatusCode::UNAUTHORIZED => {
                let renewed = session.refresh_after_rejection(current.session.expose())?;
                if renewed.session.expose() == current.session.expose() {
                    response
                } else {
                    send(&renewed).map_err(|_| {
                        Error::new(
                            Code::StoreUnreachable,
                            "The Koru API gateway connection ended.",
                        )
                    })?
                }
            }
            Ok(response) => response,
            Err(_) => {
                let renewed = session.refresh("unreachable")?;
                send(&renewed).map_err(|_| {
                    Error::new(
                        Code::StoreUnreachable,
                        "The Koru API gateway connection ended.",
                    )
                })?
            }
        };
        if response.status().is_success() {
            return response.json().map_err(|_| {
                Error::new(
                    Code::SearchUnavailable,
                    "The Koru API gateway returned an invalid response.",
                )
            });
        }
        let status = response.status();
        #[derive(serde::Deserialize)]
        struct GatewayFailureBody {
            code: String,
            message: String,
        }
        match response.json::<GatewayFailureBody>() {
            Ok(failure) => {
                let code = match failure.code.as_str() {
                    "invalid_request" | "invalid_cursor" => Code::InvalidRequest,
                    "unauthenticated" => Code::Unauthenticated,
                    "schema_too_new" => Code::SchemaTooNew,
                    "forbidden" => Code::Forbidden,
                    "ai_unavailable" | "gateway_unavailable" => Code::StoreUnreachable,
                    _ => Code::SearchUnavailable,
                };
                Err(Error::new(code, failure.message))
            }
            Err(_) => Err(Error::new(
                if status == reqwest::StatusCode::UNAUTHORIZED {
                    Code::Unauthenticated
                } else {
                    Code::SearchUnavailable
                },
                "The Koru API gateway returned an invalid error response.",
            )),
        }
    }
}

#[derive(Clone, Copy)]
enum StatusProbe {
    None,
    #[cfg(feature = "ai")]
    Assignments,
    #[cfg(feature = "ai")]
    Metrics(koru_ai_core::WorkspaceId),
}

pub struct StoreClient<'a> {
    client: &'a Client,
}

impl StoreClient<'_> {
    /// The embedded Store's own status and fine-grained capabilities. The
    /// Gateway's `/v1/status` intentionally reports domain availability, so a
    /// namespaced route preserves Store feature negotiation through it.
    pub fn status(&self) -> Result<koru_store_client::Status> {
        if self.client.gateway.is_none() {
            self.client.store.status()
        } else {
            self.client.gateway_get("/v1/store/status")
        }
    }

    pub fn search(&self, request: &SearchRequest) -> Result<SearchResponse> {
        if self.client.gateway.is_none() {
            self.client.store.search(request)
        } else {
            self.client.gateway_json("/v1/store/search", request)
        }
    }
}

impl std::ops::Deref for StoreClient<'_> {
    type Target = koru_store_client::Client;

    fn deref(&self) -> &Self::Target {
        &self.client.store
    }
}

fn store_discovery(
    gateway: &koru_api_discovery::GatewayHello,
) -> Result<koru_store_client::Discovery> {
    koru_store_client::Discovery::from_loopback_endpoint(
        &gateway.api_endpoint,
        gateway.session.expose(),
        gateway.session.expires_at_millis,
    )
}

/// [`discover_gateway`], giving up by `deadline` (TECHNICAL R11).
fn discover_gateway_by(
    segment: &str,
    root: Option<&PathBuf>,
    scopes: &[String],
    deadline: std::time::Instant,
) -> Result<koru_api_discovery::GatewayHello> {
    let hello = identity(segment, scopes.to_vec());
    match root {
        Some(root) => koru_api_discovery::connect_at_by(segment, root, &hello, deadline),
        None => koru_api_discovery::gateway_endpoint(segment)
            .and_then(|endpoint| koru_api_discovery::connect_to_by(&endpoint, &hello, deadline)),
    }
    .map_err(discovery_error)
}

fn discover_gateway(
    segment: &str,
    root: Option<&PathBuf>,
    scopes: &[String],
) -> Result<koru_api_discovery::GatewayHello> {
    let hello = identity(segment, scopes.to_vec());
    match root {
        Some(root) => koru_api_discovery::connect_at(segment, root, &hello),
        None => koru_api_discovery::connect(segment, &hello),
    }
    .map_err(discovery_error)
}

impl std::ops::Deref for Client {
    type Target = koru_store_client::Client;

    fn deref(&self) -> &Self::Target {
        &self.store
    }
}

#[cfg(feature = "ai")]
pub struct AiClient<'a> {
    client: &'a Client,
}

#[cfg(feature = "ai")]
pub type AiResult<T> = std::result::Result<T, AiFailure>;

#[cfg(feature = "ai")]
pub struct AiResponseStream {
    pub accepted: SendTurnAccepted,
    pub events: AiEventStream,
}

#[cfg(feature = "ai")]
pub struct AiEventStream {
    reader: BufReader<reqwest::blocking::Response>,
    finished: bool,
}

#[cfg(feature = "ai")]
pub struct ModelPullResponseStream {
    pub accepted: PullOllamaModelAccepted,
    pub events: ModelPullEventStream,
}

#[cfg(feature = "ai")]
pub struct ModelPullEventStream {
    reader: BufReader<reqwest::blocking::Response>,
    finished: bool,
}

#[cfg(feature = "ai")]
impl AiClient<'_> {
    pub fn bots(&self, request: &koru_ai_wire::BotCommand) -> AiResult<koru_ai_wire::BotResponse> {
        self.json(
            reqwest::Method::POST,
            "/v1/ai/bots".into(),
            Some(json_body(request)?),
        )
    }
    pub fn bot_thread(
        &self,
        request: &koru_ai_wire::bot_threads::Command,
    ) -> AiResult<koru_ai_wire::bot_threads::Response> {
        self.json(
            reqwest::Method::POST,
            "/v1/ai/bots/threads".into(),
            Some(json_body(request)?),
        )
    }
    pub fn bot_routine(
        &self,
        request: &koru_ai_wire::bot_routines::Command,
    ) -> AiResult<koru_ai_wire::bot_routines::Response> {
        self.json(
            reqwest::Method::POST,
            "/v1/ai/bots/routines".into(),
            Some(json_body(request)?),
        )
    }
    pub fn available(&self) -> bool {
        self.client.capabilities.iter().any(|value| value == "ai")
    }

    pub fn provider_settings(&self) -> AiResult<ProviderSettingsResponse> {
        self.json(
            reqwest::Method::GET,
            "/v1/ai/providers/settings".into(),
            None,
        )
    }

    pub fn select_provider(
        &self,
        request: &SelectProviderRequest,
    ) -> AiResult<ProviderSettingsResponse> {
        self.json(
            reqwest::Method::PUT,
            "/v1/ai/providers/selection".into(),
            Some(json_body(request)?),
        )
    }

    pub fn update_openai_settings(
        &self,
        request: &UpdateOpenAiSettingsRequest,
    ) -> AiResult<OpenAiSettingsView> {
        self.json(
            reqwest::Method::PUT,
            "/v1/ai/providers/openai".into(),
            Some(json_body(request)?),
        )
    }

    pub fn update_ollama_settings(
        &self,
        request: &UpdateOllamaSettingsRequest,
    ) -> AiResult<OllamaSettingsView> {
        self.json(
            reqwest::Method::PUT,
            "/v1/ai/providers/ollama".into(),
            Some(json_body(request)?),
        )
    }

    pub fn validate_provider(
        &self,
        provider: &AiProviderId,
    ) -> AiResult<ProviderValidationResponse> {
        self.json(
            reqwest::Method::POST,
            format!("/v1/ai/providers/{provider}/validate"),
            None,
        )
    }

    pub fn discover_agent_models(
        &self,
        provider: &AiProviderId,
    ) -> AiResult<koru_ai_wire::AgentModelsResponse> {
        self.json(
            reqwest::Method::POST,
            format!("/v1/ai/providers/{provider}/models"),
            None,
        )
    }

    /// **What a local agent can be told to do by name in `folder`** (koru-ai
    /// D121) — Codex's skills, for the composer's `$`. `None` is the home
    /// folder a chat's agent starts in.
    pub fn discover_agent_commands(
        &self,
        provider: &AiProviderId,
        folder: Option<&str>,
    ) -> AiResult<koru_ai_wire::AgentCommandsResponse> {
        self.json(
            reqwest::Method::POST,
            format!("/v1/ai/providers/{provider}/commands"),
            Some(json_body(&koru_ai_wire::DiscoverAgentCommandsRequest {
                folder: folder.map(str::to_owned),
            })?),
        )
    }

    /// The agent's list rebuilt first — the manual refresh: the host
    /// re-probes the agent and lists it again before answering.
    pub fn refresh_agent_models(
        &self,
        provider: &AiProviderId,
    ) -> AiResult<koru_ai_wire::AgentModelsResponse> {
        self.json(
            reqwest::Method::POST,
            format!("/v1/ai/providers/{provider}/models"),
            Some(json_body(&koru_ai_wire::DiscoverAgentModelsRequest {
                refresh: true,
            })?),
        )
    }

    pub fn pull_ollama_model(
        &self,
        request: &PullOllamaModelRequest,
    ) -> AiResult<ModelPullResponseStream> {
        let response = checked(self.execute(
            reqwest::Method::POST,
            "/v1/ai/providers/ollama/pulls".into(),
            Some(json_body(request)?),
            true,
        )?)?;
        let mut events = ModelPullEventStream {
            reader: BufReader::new(response),
            finished: false,
        };
        let Some((name, data)) = events.next_frame()? else {
            return Err(protocol_failure(
                "The model-pull response ended before acceptance.",
            ));
        };
        if name != "accepted" {
            return Err(protocol_failure(
                "The model-pull response did not begin with acceptance.",
            ));
        }
        let accepted = serde_json::from_str(&data)
            .map_err(|_| protocol_failure("The model-pull acceptance was invalid."))?;
        Ok(ModelPullResponseStream { accepted, events })
    }

    pub fn cancel_ollama_pull(&self) -> AiResult<CancelModelPullResponse> {
        self.json(
            reqwest::Method::POST,
            "/v1/ai/providers/ollama/pulls/cancel".into(),
            None,
        )
    }

    pub fn create_chat(&self, request: &CreateChatRequest) -> AiResult<CreateChatResponse> {
        self.json(
            reqwest::Method::POST,
            "/v1/ai/chats".into(),
            Some(json_body(request)?),
        )
    }

    /// **One profile's chats** (AI schema 13): what a window of that
    /// profile lists. `None` is every profile's, for a surface that belongs
    /// to none.
    pub fn list_chats(
        &self,
        profile: Option<koru_ai_core::ProfileId>,
    ) -> AiResult<koru_ai_wire::ListChatsResponse> {
        let path = match profile {
            Some(profile) => format!("/v1/ai/chats?profile={}", profile.to_storage()),
            None => "/v1/ai/chats".into(),
        };
        self.json(reqwest::Method::GET, path, None)
    }

    pub fn read_chat(&self, chat: ChatId) -> AiResult<ChatTranscript> {
        self.json(reqwest::Method::GET, format!("/v1/ai/chats/{chat}"), None)
    }

    pub fn rename_chat(
        &self,
        chat: ChatId,
        request: &koru_ai_wire::RenameChatRequest,
    ) -> AiResult<koru_ai_wire::RenameChatResponse> {
        self.json(
            reqwest::Method::PATCH,
            format!("/v1/ai/chats/{chat}"),
            Some(json_body(request)?),
        )
    }

    pub fn pin_chat(
        &self,
        chat: ChatId,
        request: &koru_ai_wire::PinChatRequest,
    ) -> AiResult<koru_ai_wire::PinChatResponse> {
        self.json(
            reqwest::Method::PATCH,
            format!("/v1/ai/chats/{chat}/pin"),
            Some(json_body(request)?),
        )
    }

    pub fn update_chat_model(
        &self,
        chat: ChatId,
        request: &UpdateChatModelRequest,
    ) -> AiResult<UpdateChatModelResponse> {
        self.json(
            reqwest::Method::PATCH,
            format!("/v1/ai/chats/{chat}/model"),
            Some(json_body(request)?),
        )
    }

    pub fn update_chat_privacy(
        &self,
        chat: ChatId,
        request: &UpdateChatPrivacyRequest,
    ) -> AiResult<UpdateChatPrivacyResponse> {
        self.json(
            reqwest::Method::PATCH,
            format!("/v1/ai/chats/{chat}/privacy"),
            Some(json_body(request)?),
        )
    }

    pub fn update_chat_agent_settings(
        &self,
        chat: ChatId,
        request: &koru_ai_wire::UpdateChatAgentSettingsRequest,
    ) -> AiResult<koru_ai_wire::UpdateChatAgentSettingsResponse> {
        self.json(
            reqwest::Method::PATCH,
            format!("/v1/ai/chats/{chat}/agent-settings"),
            Some(json_body(request)?),
        )
    }

    pub fn update_chat_folder(
        &self,
        chat: ChatId,
        request: &koru_ai_wire::UpdateChatFolderRequest,
    ) -> AiResult<koru_ai_wire::UpdateChatFolderResponse> {
        self.json(
            reqwest::Method::PATCH,
            format!("/v1/ai/chats/{chat}/folder"),
            Some(json_body(request)?),
        )
    }

    pub fn mini_app_tool(
        &self,
        request: &koru_ai_wire::MiniAppToolRequest,
    ) -> AiResult<koru_ai_wire::MiniAppToolResponse> {
        self.json(
            reqwest::Method::POST,
            "/v1/ai/tools/mini-app".into(),
            Some(json_body(request)?),
        )
    }
    pub fn tool_list_chats(
        &self,
        request: &ListChatsToolRequest,
    ) -> AiResult<ListChatsToolResponse> {
        self.json(
            reqwest::Method::POST,
            "/v1/ai/tools/chats/list".into(),
            Some(json_body(request)?),
        )
    }

    pub fn tool_search_chats(
        &self,
        request: &SearchChatsToolRequest,
    ) -> AiResult<SearchChatsToolResponse> {
        self.json(
            reqwest::Method::POST,
            "/v1/ai/tools/chats/search".into(),
            Some(json_body(request)?),
        )
    }

    pub fn tool_read_chat(&self, request: &ReadChatToolRequest) -> AiResult<ReadChatToolResponse> {
        self.json(
            reqwest::Method::POST,
            "/v1/ai/tools/chats/read".into(),
            Some(json_body(request)?),
        )
    }

    pub fn update_chat_tool_policy(
        &self,
        chat: ChatId,
        request: &UpdateChatToolPolicyRequest,
    ) -> AiResult<ChatToolPolicyResponse> {
        self.json(
            reqwest::Method::PUT,
            format!("/v1/ai/chats/{chat}/tool-policy"),
            Some(json_body(request)?),
        )
    }

    pub fn add_chat_workspace_grants(
        &self,
        chat: ChatId,
        request: &koru_ai_wire::AddChatWorkspaceGrantsRequest,
    ) -> AiResult<ChatToolPolicyResponse> {
        self.json(
            reqwest::Method::POST,
            format!("/v1/ai/chats/{chat}/tool-policy/grants"),
            Some(json_body(request)?),
        )
    }

    pub fn read_chat_tool_policy(&self, chat: ChatId) -> AiResult<ChatToolPolicyResponse> {
        self.json(
            reqwest::Method::GET,
            format!("/v1/ai/chats/{chat}/tool-policy"),
            None,
        )
    }

    pub fn usage(&self, chat: Option<ChatId>) -> AiResult<UsageResponse> {
        let path = chat.map_or_else(
            || "/v1/ai/usage".to_owned(),
            |chat| format!("/v1/ai/chats/{chat}/usage"),
        );
        self.json(reqwest::Method::GET, path, None)
    }

    pub fn delete_chat(&self, chat: ChatId) -> AiResult<DeleteChatResponse> {
        self.json(
            reqwest::Method::DELETE,
            format!("/v1/ai/chats/{chat}"),
            None,
        )
    }

    pub fn clear_history(&self) -> AiResult<ClearHistoryResponse> {
        self.json(reqwest::Method::DELETE, "/v1/ai/chats".into(), None)
    }

    pub fn clear_usage(&self) -> AiResult<ClearUsageResponse> {
        self.json(reqwest::Method::DELETE, "/v1/ai/usage".into(), None)
    }

    pub fn search(&self, request: &AiSearchRequest) -> AiResult<AiSearchResponse> {
        self.json(
            reqwest::Method::POST,
            "/v1/ai/search".into(),
            Some(json_body(request)?),
        )
    }

    pub fn feedback(
        &self,
        message: MessageId,
        request: &FeedbackRequest,
    ) -> AiResult<FeedbackResponse> {
        self.json(
            reqwest::Method::PUT,
            format!("/v1/ai/messages/{message}/feedback"),
            Some(json_body(request)?),
        )
    }

    pub fn branch_chat(
        &self,
        chat: ChatId,
        request: &BranchChatRequest,
    ) -> AiResult<BranchChatResponse> {
        self.json(
            reqwest::Method::POST,
            format!("/v1/ai/chats/{chat}/branches"),
            Some(json_body(request)?),
        )
    }

    pub fn send_turn(&self, request: &SendTurnRequest) -> AiResult<AiResponseStream> {
        let response = self.execute(
            reqwest::Method::POST,
            format!("/v1/ai/chats/{}/turns", request.chat_id),
            Some(json_body(request)?),
            true,
        )?;
        self.ai_stream(checked(response)?)
    }

    pub fn retry_turn(
        &self,
        chat: ChatId,
        request: &RetryTurnRequest,
    ) -> AiResult<AiResponseStream> {
        let response = checked(self.execute(
            reqwest::Method::POST,
            format!("/v1/ai/chats/{chat}/retries"),
            Some(json_body(request)?),
            true,
        )?)?;
        self.ai_stream(response)
    }

    pub fn export_chat(
        &self,
        chat: ChatId,
        request: &ExportChatRequest,
    ) -> AiResult<ExportChatResponse> {
        self.json(
            reqwest::Method::POST,
            format!("/v1/ai/chats/{chat}/exports"),
            Some(json_body(request)?),
        )
    }

    pub fn read_export(&self, export: DocumentExportId) -> AiResult<ExportChatResponse> {
        self.json(
            reqwest::Method::GET,
            format!("/v1/ai/exports/{export}"),
            None,
        )
    }

    fn ai_stream(&self, response: reqwest::blocking::Response) -> AiResult<AiResponseStream> {
        let mut events = AiEventStream {
            reader: BufReader::new(response),
            finished: false,
        };
        let Some((name, data)) = events.next_frame()? else {
            return Err(protocol_failure("The AI response ended before acceptance."));
        };
        if name != "accepted" {
            return Err(protocol_failure(
                "The AI response did not begin with durable acceptance.",
            ));
        }
        let accepted = serde_json::from_str(&data)
            .map_err(|_| protocol_failure("The AI acceptance event was invalid."))?;
        Ok(AiResponseStream { accepted, events })
    }

    pub fn read_attempt(&self, attempt: InferenceAttemptId) -> AiResult<AttemptResponse> {
        self.json(
            reqwest::Method::GET,
            format!("/v1/ai/attempts/{attempt}"),
            None,
        )
    }

    pub fn cancel_attempt(&self, attempt: InferenceAttemptId) -> AiResult<CancelAttemptResponse> {
        self.json(
            reqwest::Method::POST,
            format!("/v1/ai/attempts/{attempt}/cancel"),
            None,
        )
    }

    /// Send text into a running local agent reply (a steer). Answered once
    /// the agent took it; `steer_unavailable` when the reply cannot take
    /// text now, and the caller sends the message after the reply instead.
    pub fn steer_attempt(
        &self,
        attempt: InferenceAttemptId,
        request: &koru_ai_wire::SteerAttemptRequest,
    ) -> AiResult<koru_ai_wire::SteerAttemptResponse> {
        self.json(
            reqwest::Method::POST,
            format!("/v1/ai/attempts/{attempt}/steer"),
            Some(json_body(request)?),
        )
    }

    /// Approve a pending tool call. `choice` is the id of the option a local
    /// agent offered for its permission request; a workspace tool takes none.
    pub fn approve_tool_call(
        &self,
        tool: ToolInvocationId,
        choice: Option<String>,
    ) -> AiResult<ToolDecisionResponse> {
        self.json(
            reqwest::Method::POST,
            format!("/v1/ai/tool-calls/{tool}/approve"),
            tool_decision_body(choice)?,
        )
    }

    /// **Answer a local agent's questions** (koru-ai D108): their row is
    /// approved with an answer per question. A skip is
    /// [`Self::deny_tool_call`] with no choice.
    pub fn answer_tool_questions(
        &self,
        tool: ToolInvocationId,
        answers: Vec<koru_ai_core::AgentAnswer>,
    ) -> AiResult<ToolDecisionResponse> {
        self.json(
            reqwest::Method::POST,
            format!("/v1/ai/tool-calls/{tool}/approve"),
            Some(json_body(&koru_ai_wire::ToolDecisionRequest {
                choice: None,
                answers: Some(answers),
            })?),
        )
    }

    pub fn deny_tool_call(
        &self,
        tool: ToolInvocationId,
        choice: Option<String>,
    ) -> AiResult<ToolDecisionResponse> {
        self.json(
            reqwest::Method::POST,
            format!("/v1/ai/tool-calls/{tool}/deny"),
            tool_decision_body(choice)?,
        )
    }

    /// Store one picture or file for a local agent chat's next message
    /// (chat-attachments). The name and size are checked here first, as the
    /// service will check them again with the content; the bytes are the
    /// body, so no path crosses. Blocking: call it off the UI thread.
    pub fn put_attachment(
        &self,
        chat: ChatId,
        attachment: koru_ai_core::ChatAttachmentId,
        file_name: &str,
        source: koru_ai_core::AttachmentSource,
        bytes: Bytes,
    ) -> AiResult<koru_ai_wire::ChatAttachmentResponse> {
        if bytes.len() as u64 > koru_ai_core::attachments::MAX_ATTACHMENT_BYTES {
            return Err(local_attachment_failure(
                koru_ai_wire::attachment_codes::TOO_LARGE,
                "The attachment is larger than the limit.",
            ));
        }
        if koru_ai_core::attachments::allowed_type(file_name).is_none() {
            return Err(local_attachment_failure(
                koru_ai_wire::attachment_codes::TYPE_NOT_ALLOWED,
                "This type of file can't be attached.",
            ));
        }
        let path = format!(
            "/v1/ai/chats/{chat}/attachments/{attachment}?name={}&source={}",
            percent_encode_query(file_name),
            source.as_token()
        );
        checked(self.execute_with(
            reqwest::Method::PUT,
            path,
            Some((bytes, "application/octet-stream")),
            false,
        )?)?
        .json()
        .map_err(|_| protocol_failure("The AI response body was invalid."))
    }

    /// Remove a staged attachment. A sent one answers `attachment_sent`.
    pub fn remove_attachment(
        &self,
        chat: ChatId,
        attachment: koru_ai_core::ChatAttachmentId,
    ) -> AiResult<koru_ai_wire::RemoveAttachmentResponse> {
        self.json(
            reqwest::Method::DELETE,
            format!("/v1/ai/chats/{chat}/attachments/{attachment}"),
            None,
        )
    }

    /// Stage an absolute local file or folder path without reading bytes.
    /// Blocking: call it off the UI thread.
    pub fn reference_attachment(
        &self,
        chat: ChatId,
        request: koru_ai_wire::ReferenceAttachmentRequest,
    ) -> AiResult<koru_ai_wire::ChatAttachmentResponse> {
        self.json(
            reqwest::Method::POST,
            format!("/v1/ai/chats/{chat}/attachments/reference"),
            Some(json_body(&request)?),
        )
    }

    /// Copy a granted workspace file into a staged chat attachment.
    /// Blocking: call it off the UI thread.
    pub fn from_workspace_attachment(
        &self,
        chat: ChatId,
        request: koru_ai_wire::FromWorkspaceAttachmentRequest,
    ) -> AiResult<koru_ai_wire::ChatAttachmentResponse> {
        self.json(
            reqwest::Method::POST,
            format!("/v1/ai/chats/{chat}/attachments/from-workspace"),
            Some(json_body(&request)?),
        )
    }

    /// Copy a sent attachment's bytes into a new staged id for recall.
    pub fn restage_attachment(
        &self,
        chat: ChatId,
        source: koru_ai_core::ChatAttachmentId,
        new_id: koru_ai_core::ChatAttachmentId,
    ) -> AiResult<koru_ai_wire::ChatAttachmentResponse> {
        self.json(
            reqwest::Method::POST,
            format!("/v1/ai/chats/{chat}/attachments/{source}/restage"),
            Some(json_body(&koru_ai_wire::RestageAttachmentRequest {
                new_id,
            })?),
        )
    }

    /// An attachment's stored original.
    pub fn attachment_bytes(
        &self,
        chat: ChatId,
        attachment: koru_ai_core::ChatAttachmentId,
    ) -> AiResult<Vec<u8>> {
        self.bytes(format!("/v1/ai/chats/{chat}/attachments/{attachment}"))
    }

    /// An original published by a Bot. The gateway verifies membership in
    /// this thread's deliverables before returning the attachment bytes.
    pub fn artifact_bytes(
        &self,
        thread: ChatId,
        attachment: koru_ai_core::ChatAttachmentId,
    ) -> AiResult<Vec<u8>> {
        self.bytes(format!(
            "/v1/ai/chats/{thread}/attachments/{attachment}?artifact=true"
        ))
    }

    /// A picture attachment's PNG thumbnail, at most 512 px on its long edge.
    pub fn attachment_thumbnail(
        &self,
        chat: ChatId,
        attachment: koru_ai_core::ChatAttachmentId,
    ) -> AiResult<Vec<u8>> {
        self.bytes(format!(
            "/v1/ai/chats/{chat}/attachments/{attachment}/thumbnail"
        ))
    }

    fn bytes(&self, path: String) -> AiResult<Vec<u8>> {
        checked(self.execute(reqwest::Method::GET, path, None, false)?)?
            .bytes()
            .map(|bytes| bytes.to_vec())
            .map_err(|_| transport_failure_message())
    }

    fn json<T: serde::de::DeserializeOwned>(
        &self,
        method: reqwest::Method,
        path: String,
        body: Option<Bytes>,
    ) -> AiResult<T> {
        checked(self.execute(method, path, body, false)?)?
            .json()
            .map_err(|_| protocol_failure("The AI response body was invalid."))
    }

    fn execute(
        &self,
        method: reqwest::Method,
        path: String,
        body: Option<Bytes>,
        streaming: bool,
    ) -> AiResult<reqwest::blocking::Response> {
        self.execute_with(
            method,
            path,
            body.map(|body| (body, "application/json")),
            streaming,
        )
    }

    fn execute_with(
        &self,
        method: reqwest::Method,
        path: String,
        body: Option<(Bytes, &'static str)>,
        streaming: bool,
    ) -> AiResult<reqwest::blocking::Response> {
        let session = self.client.gateway.as_ref().ok_or_else(|| AiFailure {
            code: "ai_unavailable".into(),
            message: "This client was not created from a Koru API gateway session.".into(),
            retryable: true,
            details: Default::default(),
        })?;
        let current = session.current().map_err(gateway_failure)?;
        let http = if streaming {
            self.client.stream_http.as_ref()
        } else {
            self.client.http.as_ref()
        }
        .expect("a gateway session owns its HTTP adapters");
        let send = |current: &koru_api_discovery::GatewayHello| {
            let mut request = http
                .request(method.clone(), format!("{}{}", current.api_endpoint, path))
                .bearer_auth(current.session.expose());
            if let Some((body, content_type)) = &body {
                request = request
                    .header(reqwest::header::CONTENT_TYPE, *content_type)
                    .body(body.clone());
            }
            request.send()
        };
        match send(&current) {
            Ok(response) if response.status() == reqwest::StatusCode::UNAUTHORIZED => {
                let renewed = session
                    .refresh_after_rejection(current.session.expose())
                    .map_err(gateway_failure)?;
                if renewed.session.expose() == current.session.expose() {
                    Ok(response)
                } else {
                    send(&renewed).map_err(transport_failure)
                }
            }
            Ok(response) => Ok(response),
            Err(_) => {
                let renewed = session.refresh("unreachable").map_err(gateway_failure)?;
                send(&renewed).map_err(transport_failure)
            }
        }
    }
}

#[cfg(feature = "ai")]
impl Iterator for AiEventStream {
    type Item = AiResult<StreamEvent>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if self.finished {
                return None;
            }
            match self.next_frame() {
                Ok(Some((name, data))) if name == "event" => match decode_ai_event(&data) {
                    Ok(Some(event)) => return Some(Ok(event)),
                    Ok(None) => continue,
                    Err(error) => return Some(Err(error)),
                },
                Ok(Some(_)) => {
                    return Some(Err(protocol_failure(
                        "The AI stream contained an unknown event kind.",
                    )));
                }
                Ok(None) => {
                    self.finished = true;
                    return None;
                }
                Err(error) => {
                    self.finished = true;
                    return Some(Err(error));
                }
            }
        }
    }
}

#[cfg(feature = "ai")]
fn decode_ai_event(data: &str) -> AiResult<Option<StreamEvent>> {
    let value: serde_json::Value = serde_json::from_str(data)
        .map_err(|_| protocol_failure("An AI stream event was invalid."))?;
    let event_type = value
        .get("event")
        .and_then(|event| event.get("type"))
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| protocol_failure("An AI stream event was invalid."))?;
    if !matches!(
        event_type,
        "started"
            | "mini_app_created"
            | "mini_app_updated"
            | "text_delta"
            | "usage"
            | "tool_activity"
            | "notice"
            | "web_search"
            | "citation"
            | "completed"
            | "failed"
            | "cancelled"
            | "needed_you"
    ) {
        return Ok(None);
    }
    serde_json::from_value(value)
        .map(Some)
        .map_err(|_| protocol_failure("An AI stream event was invalid."))
}

#[cfg(feature = "ai")]
impl AiEventStream {
    fn next_frame(&mut self) -> AiResult<Option<(String, String)>> {
        read_sse_frame(&mut self.reader)
    }
}

#[cfg(feature = "ai")]
impl Iterator for ModelPullEventStream {
    type Item = AiResult<ModelPullEvent>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.finished {
            return None;
        }
        match self.next_frame() {
            Ok(Some((name, data))) if name == "event" => Some(
                serde_json::from_str(&data)
                    .map_err(|_| protocol_failure("A model-pull event was invalid.")),
            ),
            Ok(Some(_)) => Some(Err(protocol_failure(
                "The model-pull stream contained an unknown event kind.",
            ))),
            Ok(None) => {
                self.finished = true;
                None
            }
            Err(error) => {
                self.finished = true;
                Some(Err(error))
            }
        }
    }
}

#[cfg(feature = "ai")]
impl ModelPullEventStream {
    fn next_frame(&mut self) -> AiResult<Option<(String, String)>> {
        read_sse_frame(&mut self.reader)
    }
}

/// One `event:`/`data:` frame. Comment lines (`: keep-alive`, which the
/// gateway sends while an agent is quiet) and the blank lines after them are
/// skipped, so they never reach a caller as a frame.
#[cfg(feature = "ai")]
fn read_sse_frame(reader: &mut impl BufRead) -> AiResult<Option<(String, String)>> {
    let mut name = String::new();
    let mut data = Vec::new();
    loop {
        let mut line = String::new();
        let read = reader
            .read_line(&mut line)
            .map_err(|_| transport_failure_message())?;
        if read == 0 {
            return if name.is_empty() && data.is_empty() {
                Ok(None)
            } else {
                Err(protocol_failure("The AI stream ended mid-event."))
            };
        }
        let line = line.trim_end_matches(['\r', '\n']);
        if line.is_empty() {
            if name.is_empty() && data.is_empty() {
                continue;
            }
            return Ok(Some((name, data.join("\n"))));
        }
        if let Some(value) = line.strip_prefix("event:") {
            name = value.trim_start().to_owned();
        } else if let Some(value) = line.strip_prefix("data:") {
            data.push(value.trim_start().to_owned());
        }
    }
}

/// A tool decision travels with a body only when it carries a choice, so a
/// gateway that predates the body sees the same empty POST it always did.
#[cfg(feature = "ai")]
fn tool_decision_body(choice: Option<String>) -> AiResult<Option<Bytes>> {
    choice
        .map(|choice| {
            json_body(&koru_ai_wire::ToolDecisionRequest {
                choice: Some(choice),
                answers: None,
            })
        })
        .transpose()
}

/// A refusal the client makes before anything is sent, with the code the
/// service would answer.
#[cfg(feature = "ai")]
fn local_attachment_failure(code: &str, message: &str) -> AiFailure {
    AiFailure {
        code: code.into(),
        message: message.into(),
        retryable: false,
        details: Default::default(),
    }
}

/// Percent-encode a query value: unreserved characters stay, every other
/// byte of its UTF-8 is `%XX`.
#[cfg(feature = "ai")]
fn percent_encode_query(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

#[cfg(feature = "ai")]
fn json_body<T: serde::Serialize>(value: &T) -> AiResult<Bytes> {
    serde_json::to_vec(value)
        .map(Bytes::from)
        .map_err(|_| protocol_failure("The AI request could not be encoded."))
}

#[cfg(feature = "ai")]
fn checked(response: reqwest::blocking::Response) -> AiResult<reqwest::blocking::Response> {
    if response.status().is_success() {
        return Ok(response);
    }
    let status = response.status();
    match response.json::<AiFailure>() {
        Ok(failure) => Err(failure),
        Err(_) => Err(AiFailure {
            code: if status == reqwest::StatusCode::UNAUTHORIZED {
                "unauthenticated"
            } else {
                "gateway_failure"
            }
            .into(),
            message: "The Koru API gateway returned an invalid error response.".into(),
            retryable: status.is_server_error(),
            details: Default::default(),
        }),
    }
}

#[cfg(feature = "ai")]
fn protocol_failure(message: &str) -> AiFailure {
    AiFailure {
        code: "invalid_response".into(),
        message: message.into(),
        retryable: true,
        details: Default::default(),
    }
}

#[cfg(feature = "ai")]
fn gateway_failure(error: Error) -> AiFailure {
    AiFailure {
        code: "gateway_unavailable".into(),
        message: error.to_string(),
        retryable: true,
        details: Default::default(),
    }
}

#[cfg(feature = "ai")]
fn transport_failure(_: reqwest::Error) -> AiFailure {
    transport_failure_message()
}

#[cfg(feature = "ai")]
fn transport_failure_message() -> AiFailure {
    AiFailure {
        code: "gateway_unavailable".into(),
        message: "The Koru API gateway connection ended.".into(),
        retryable: true,
        details: Default::default(),
    }
}

fn now_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(i64::MAX as u128) as i64
}

fn identity(segment: &str, requested_scopes: Vec<String>) -> koru_api_discovery::ClientHello {
    koru_api_discovery::ClientHello {
        product: "koru-api-client".into(),
        client_version: env!("CARGO_PKG_VERSION").into(),
        segment: segment.into(),
        api_version: koru_api_wire::API_VERSION,
        requested_scopes,
        // **Never asked for on this path.** A grant is a first-party window's
        // to obtain and to present; `identity` serves every caller of this
        // crate, including MCP servers and scripts, and one that fetched a
        // grant on their behalf would be handing out the thing the grant
        // exists to withhold. A window builds its own hello — see
        // [`grants::request`] — and asks for it deliberately.
        grant: None,
    }
}

/// The same hello, from a window that has asked its supervisor to vouch for it.
///
/// **The one place a grant is fetched.** It is deliberately not reachable from
/// [`identity`]: that serves every caller of this crate, MCP servers and
/// scripts included, and one that fetched a grant on their behalf would be
/// handing out the thing the grant exists to withhold.
fn first_party_identity(
    segment: &str,
    root: Option<&Path>,
    requested_scopes: Vec<String>,
) -> koru_api_discovery::ClientHello {
    // Any failure is no grant. The Agent refusing, no Agent listening, a
    // framing mismatch — each means this process is not vouched for right now,
    // and a hello without a grant is admitted with the ordinary scopes.
    let grant = grants::agent_endpoint(segment, root)
        .and_then(|endpoint| grants::request(&endpoint))
        .ok();
    koru_api_discovery::ClientHello {
        grant,
        ..identity(segment, requested_scopes)
    }
}

fn discovery_error(error: koru_api_discovery::DiscoveryError) -> Error {
    let code = match error {
        koru_api_discovery::DiscoveryError::NotRunning(_) => Code::StoreUnreachable,
        koru_api_discovery::DiscoveryError::Incompatible { .. } => Code::ApiVersionUnsupported,
        koru_api_discovery::DiscoveryError::Ipc(_)
        | koru_api_discovery::DiscoveryError::Handshake(_) => Code::StorageFailed,
    };
    Error::new(code, error.to_string())
}

/// Ask Agent for gateway readiness without receiving any credential from it.
/// This is used by independent product hosts such as MCP; a Koru window already
/// has a long-lived Agent link and normally reaches `connect` after its own
/// readiness request.
fn ensure_gateway_with_agent(segment: &str) -> Result<()> {
    use koru_agent_wire::{
        AgentGreeting, FRAME_VERSION, FromAgent, FromShell, PROTOCOL_VERSION, Request, Response,
        Service, ShellHello,
    };

    let endpoint = koru_ipc::Endpoint::for_service(koru_ipc::AGENT, segment)
        .map_err(|error| boundary_error(error.to_string()))?;
    let mut stream = match koru_ipc::connect(&endpoint) {
        Ok(stream) => stream,
        Err(_) => {
            spawn_agent()?;
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
            loop {
                match koru_ipc::connect(&endpoint) {
                    Ok(stream) => break stream,
                    Err(error) if std::time::Instant::now() >= deadline => {
                        return Err(boundary_error(format!(
                            "the Agent did not start within three seconds: {error}"
                        )));
                    }
                    Err(_) => std::thread::sleep(std::time::Duration::from_millis(25)),
                }
            }
        }
    };
    koru_ipc::set_timeouts(&stream, Some(std::time::Duration::from_secs(12)));
    koru_ipc::frame::write_frame(
        &mut stream,
        FRAME_VERSION,
        &ShellHello {
            product: "koru-api-client".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            protocol_version: PROTOCOL_VERSION,
        },
    )
    .and_then(|()| stream.flush())
    .map_err(|error| boundary_error(format!("Agent greeting failed: {error}")))?;
    let (version, greeting): (u8, AgentGreeting) = koru_ipc::frame::read_frame(&mut stream)
        .map_err(|error| boundary_error(format!("Agent greeting failed: {error}")))?;
    if version != FRAME_VERSION {
        return Err(boundary_error("the Agent framing version is incompatible"));
    }
    if !matches!(greeting, AgentGreeting::Welcome(_)) {
        return Err(boundary_error("the Agent protocol version is incompatible"));
    }
    koru_ipc::frame::write_frame(
        &mut stream,
        FRAME_VERSION,
        &FromShell::Request {
            id: 1,
            body: Request::EnsureService {
                service: Service::ApiGateway,
            },
        },
    )
    .and_then(|()| stream.flush())
    .map_err(|error| boundary_error(format!("Agent readiness request failed: {error}")))?;
    loop {
        let (version, answer): (u8, FromAgent) = koru_ipc::frame::read_frame(&mut stream)
            .map_err(|error| boundary_error(format!("Agent readiness response failed: {error}")))?;
        if version != FRAME_VERSION {
            return Err(boundary_error("the Agent framing version changed"));
        }
        match answer {
            FromAgent::Response {
                id: 1,
                body: Response::Ok,
            } => return Ok(()),
            FromAgent::Response {
                id: 1,
                body: Response::Failed { message, .. },
            } => return Err(boundary_error(message)),
            _ => {}
        }
    }
}

/// How often [`Client::ensure_by`] looks again for an Agent or a gateway
/// that is starting.
const ENSURE_POLL: std::time::Duration = std::time::Duration::from_millis(25);

/// What is left of `deadline`, or an error once nothing is.
fn left_of(deadline: std::time::Instant, waiting_for: &str) -> Result<std::time::Duration> {
    let left = deadline.saturating_duration_since(std::time::Instant::now());
    if left.is_zero() {
        return Err(boundary_error(format!(
            "Koru did not answer in time: {waiting_for}"
        )));
    }
    Ok(left)
}

/// The error for a wait given up on at the deadline, as [`left_of`] words it.
fn not_in_time(waiting_for: &str) -> Error {
    boundary_error(format!("Koru did not answer in time: {waiting_for}"))
}

/// [`ensure_gateway_with_agent`] for one root and by one deadline: every
/// connect, read and write is given only what remains of it, and nothing is
/// sent once it has passed.
///
/// **On Windows the socket timeouts set nothing** (a named pipe has none, and
/// its connect can wait for a busy pipe without limit), so each connect and
/// the exchange run under [`koru_ipc::by_deadline`], which stops waiting at
/// the deadline. Elsewhere that runs them here, exactly as before. The Agent
/// is still started from this thread, and never once the deadline has passed.
fn ensure_gateway_by(
    segment: &str,
    root: Option<&Path>,
    deadline: std::time::Instant,
    start: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let endpoint = match root {
        Some(root) => koru_ipc::Endpoint::for_service_channel_root(koru_ipc::AGENT, segment, root),
        None => koru_ipc::Endpoint::for_service(koru_ipc::AGENT, segment),
    }
    .map_err(|error| boundary_error(error.to_string()))?;
    let dial = |left: std::time::Duration, waiting_for: &str| {
        let endpoint = endpoint.clone();
        koru_ipc::by_deadline(deadline, move || {
            koru_ipc::connect_timed(&endpoint, left).ok()
        })
        .ok_or_else(|| not_in_time(waiting_for))
    };
    let stream = match dial(left_of(deadline, "the Agent")?, "the Agent")? {
        Some(stream) => stream,
        None => {
            start()?;
            loop {
                let left = left_of(deadline, "the Agent did not start")?;
                match dial(left, "the Agent did not start")? {
                    Some(stream) => break stream,
                    None => std::thread::sleep(left.min(ENSURE_POLL)),
                }
            }
        }
    };
    koru_ipc::by_deadline(deadline, move || ask_for_the_gateway(stream, deadline))
        .unwrap_or_else(|| Err(not_in_time("the gateway")))
}

/// Greet the Agent on `stream` and ask it for the gateway, every wait cut to
/// what remains of `deadline` ([`ensure_gateway_by`]).
fn ask_for_the_gateway(mut stream: koru_ipc::Stream, deadline: std::time::Instant) -> Result<()> {
    use koru_agent_wire::{
        AgentGreeting, FRAME_VERSION, FromAgent, FromShell, PROTOCOL_VERSION, Request, Response,
        Service, ShellHello,
    };

    koru_ipc::set_timeouts(&stream, Some(left_of(deadline, "the Agent's greeting")?));
    koru_ipc::frame::write_frame(
        &mut stream,
        FRAME_VERSION,
        &ShellHello {
            product: "koru-api-client".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            protocol_version: PROTOCOL_VERSION,
        },
    )
    .and_then(|()| stream.flush())
    .map_err(|error| boundary_error(format!("Agent greeting failed: {error}")))?;
    koru_ipc::set_timeouts(&stream, Some(left_of(deadline, "the Agent's greeting")?));
    let (version, greeting): (u8, AgentGreeting) = koru_ipc::frame::read_frame(&mut stream)
        .map_err(|error| boundary_error(format!("Agent greeting failed: {error}")))?;
    if version != FRAME_VERSION {
        return Err(boundary_error("the Agent framing version is incompatible"));
    }
    if !matches!(greeting, AgentGreeting::Welcome(_)) {
        return Err(boundary_error("the Agent protocol version is incompatible"));
    }
    koru_ipc::set_timeouts(&stream, Some(left_of(deadline, "the gateway")?));
    koru_ipc::frame::write_frame(
        &mut stream,
        FRAME_VERSION,
        &FromShell::Request {
            id: 1,
            body: Request::EnsureService {
                service: Service::ApiGateway,
            },
        },
    )
    .and_then(|()| stream.flush())
    .map_err(|error| boundary_error(format!("Agent readiness request failed: {error}")))?;
    loop {
        koru_ipc::set_timeouts(&stream, Some(left_of(deadline, "the gateway")?));
        let (version, answer): (u8, FromAgent) = koru_ipc::frame::read_frame(&mut stream)
            .map_err(|error| boundary_error(format!("Agent readiness response failed: {error}")))?;
        if version != FRAME_VERSION {
            return Err(boundary_error("the Agent framing version changed"));
        }
        match answer {
            FromAgent::Response {
                id: 1,
                body: Response::Ok,
            } => return Ok(()),
            FromAgent::Response {
                id: 1,
                body: Response::Failed { message, .. },
            } => return Err(boundary_error(message)),
            _ => {}
        }
    }
}

/// The Agent beside this build: the only one this client ever starts. No
/// search path and no installed copy is consulted.
fn agent_beside_this_build() -> Result<PathBuf> {
    let executable = std::env::current_exe()
        .map_err(|error| boundary_error(format!("cannot locate this executable: {error}")))?;
    let agent = executable
        .parent()
        .ok_or_else(|| boundary_error("this executable has no parent directory"))?
        .join(if cfg!(windows) {
            "koru-agent.exe"
        } else {
            "koru-agent"
        });
    if !agent.is_file() {
        return Err(boundary_error(format!(
            "Koru Agent is not beside this build at {}",
            agent.display()
        )));
    }
    Ok(agent)
}

/// Start the Agent beside this build for `root` (`--root <root>`), or for
/// the channel's own root with `None`. **In a process group of its own** on
/// Unix, so that a browser ending its native host's group does not end the
/// Agent the helper started.
fn spawn_agent_at(root: Option<&Path>) -> Result<()> {
    let mut command = std::process::Command::new(agent_beside_this_build()?);
    if let Some(root) = root {
        command.arg("--root").arg(root);
    }
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    spawn_detached(&mut command)
        .map(|_| ())
        .map_err(|error| boundary_error(format!("Koru Agent could not start: {error}")))
}

fn spawn_agent() -> Result<()> {
    let executable = std::env::current_exe()
        .map_err(|error| boundary_error(format!("cannot locate this executable: {error}")))?;
    let agent = executable
        .parent()
        .ok_or_else(|| boundary_error("this executable has no parent directory"))?
        .join(if cfg!(windows) {
            "koru-agent.exe"
        } else {
            "koru-agent"
        });
    if !agent.is_file() {
        return Err(boundary_error(format!(
            "Koru Agent is not beside this build at {}",
            agent.display()
        )));
    }
    let mut command = std::process::Command::new(agent);
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    spawn_detached(&mut command)
        .map(|_| ())
        .map_err(|error| boundary_error(format!("Koru Agent could not start: {error}")))
}

/// Windows creation flags for the Agent: no console, a process group of its
/// own, and out of the caller's job.
const DETACHED_PROCESS: u32 = 0x0000_0008;
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
const ERROR_ACCESS_DENIED: i32 = 5;

/// Start the Agent so that it outlives its caller.
///
/// **Out of the caller's job, where the job allows it.** Firefox on Windows
/// runs a native host inside a job that is closed with the port, and a job's
/// processes end with it: without `CREATE_BREAKAWAY_FROM_JOB`, closing the
/// port would stop the Agent and the Store the helper started (TECHNICAL §10).
/// A job that does not allow breakaway refuses the flag with
/// `ERROR_ACCESS_DENIED`; the start is then made exactly as before, which is
/// also what `koru-mcp` gets when its host's job is such a one.
fn spawn_detached(command: &mut std::process::Command) -> std::io::Result<std::process::Child> {
    spawn_with_breakaway(cfg!(windows), |flags| {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(flags);
        }
        #[cfg(not(windows))]
        let _ = flags;
        command.spawn()
    })
}

/// The tries, apart from the process start so the rule is testable on any
/// platform: on Windows with breakaway first, and without it only when a job
/// refused it; elsewhere one start with no flags.
fn spawn_with_breakaway<T>(
    windows: bool,
    mut spawn: impl FnMut(u32) -> std::io::Result<T>,
) -> std::io::Result<T> {
    let plain = DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP;
    if !windows {
        return spawn(0);
    }
    match spawn(plain | CREATE_BREAKAWAY_FROM_JOB) {
        Err(error) if error.raw_os_error() == Some(ERROR_ACCESS_DENIED) => spawn(plain),
        other => other,
    }
}

fn boundary_error(message: impl Into<String>) -> Error {
    Error::new(Code::StoreUnreachable, message.into())
}

#[cfg(test)]
mod ensure_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "ai")]
    mod room_compat;

    /// **The bounded renewal gives up by the deadline it is given** (web
    /// clipper PLAN, Increment 4: a stalled greeting during renewal with
    /// 100 ms left). `connect_by`'s renewal reaches the root's gateway, which
    /// accepted and never greeted; the call answers within the budget.
    #[test]
    fn a_bounded_renewal_against_a_stalled_greeting_answers_within_the_budget() {
        let root = tempfile::tempdir().expect("temp root");
        let segment = "internal-debug";
        let endpoint =
            koru_api_discovery::gateway_endpoint_at(segment, root.path()).expect("endpoint");
        let listener = koru_ipc::Listener::bind(endpoint).expect("bind");
        let (release, held) = std::sync::mpsc::channel::<()>();
        let stalled = std::thread::spawn(move || {
            let stream = listener.accept().expect("accept");
            let _ = held.recv();
            drop(stream);
        });
        let started = std::time::Instant::now();
        let answer = discover_gateway_by(
            segment,
            Some(&root.path().to_path_buf()),
            &[],
            started + std::time::Duration::from_millis(100),
        );
        let took = started.elapsed();
        let _ = release.send(());
        stalled.join().expect("join");
        assert!(answer.is_err());
        assert!(
            took < std::time::Duration::from_millis(1_000),
            "took {took:?}"
        );
    }

    /// A session with no bounded renewal does not fall back to the ordinary
    /// one, whose bound is its own: within a deadline it cannot renew.
    #[test]
    fn a_session_without_a_bounded_renewal_refuses_to_renew_within_a_deadline() {
        let session = GatewaySession {
            current: RwLock::new(koru_api_discovery::GatewayHello {
                api_version: koru_api_wire::API_VERSION,
                segment: "internal-debug".into(),
                gateway_version: env!("CARGO_PKG_VERSION").into(),
                api_endpoint: "http://127.0.0.1:9".into(),
                instance_id: "test".into(),
                supervisor_launch_id: None,
                capabilities: vec!["store".into()],
                session: koru_api_discovery::SessionCredential::new("secret".into(), 1),
            }),
            refresh_gate: Mutex::new(()),
            renewal: Some(Arc::new(|| panic!("the unbounded renewal was used"))),
            renewal_by: None,
        };
        assert!(
            session
                .refresh_by(std::time::Instant::now() + std::time::Duration::from_secs(30))
                .is_err()
        );
    }

    /// **A quiet agent is not a dropped stream.** The gateway's keep-alive
    /// comments between two events are skipped: the reader sees the two
    /// events and then the end, nothing in between.
    #[cfg(feature = "ai")]
    #[test]
    fn keep_alive_comments_between_events_are_skipped() {
        let wire = b"event: event\ndata: {\"a\":1}\n\n: keep-alive\n\n: keep-alive\n\nevent: event\ndata: {\"b\":2}\n\n";
        let mut reader = std::io::Cursor::new(&wire[..]);
        assert_eq!(
            read_sse_frame(&mut reader).unwrap(),
            Some(("event".into(), r#"{"a":1}"#.into()))
        );
        assert_eq!(
            read_sse_frame(&mut reader).unwrap(),
            Some(("event".into(), r#"{"b":2}"#.into()))
        );
        assert_eq!(read_sse_frame(&mut reader).unwrap(), None);
    }

    #[cfg(feature = "ai")]
    #[test]
    fn ai_namespace_stays_disabled_without_the_capability() {
        let client = Client::from_gateway(koru_api_discovery::GatewayHello {
            api_version: koru_api_wire::API_VERSION,
            segment: "internal-debug".into(),
            gateway_version: env!("CARGO_PKG_VERSION").into(),
            api_endpoint: "http://127.0.0.1:9".into(),
            instance_id: "test".into(),
            supervisor_launch_id: None,
            capabilities: vec!["store".into(), "ai-disabled".into()],
            session: koru_api_discovery::SessionCredential::new("secret".into(), i64::MAX),
        })
        .unwrap();
        assert!(!client.ai().available());
        assert!(
            !client.events().available(),
            "events stays unavailable until the gateway hello says otherwise"
        );
    }

    #[test]
    fn the_events_namespace_follows_its_capability() {
        let client = Client::from_gateway(koru_api_discovery::GatewayHello {
            api_version: koru_api_wire::API_VERSION,
            segment: "internal-debug".into(),
            gateway_version: env!("CARGO_PKG_VERSION").into(),
            api_endpoint: "http://127.0.0.1:9".into(),
            instance_id: "test".into(),
            supervisor_launch_id: None,
            capabilities: vec!["store".into(), "events".into()],
            session: koru_api_discovery::SessionCredential::new("secret".into(), i64::MAX),
        })
        .unwrap();
        assert!(client.events().available());
    }

    #[cfg(feature = "ai")]
    #[test]
    fn unknown_ai_event_variants_are_skipped_but_malformed_known_events_fail() {
        let unknown = r#"{"version":1,"sequence":2,"event":{"type":"future_signal"}}"#;
        assert!(decode_ai_event(unknown).unwrap().is_none());

        for event_type in ["text_delta", "mini_app_created", "mini_app_updated"] {
            let malformed =
                format!(r#"{{"version":1,"sequence":2,"event":{{"type":"{event_type}"}}}}"#);
            assert_eq!(
                decode_ai_event(&malformed).unwrap_err().code,
                "invalid_response"
            );
        }
    }

    #[cfg(feature = "ai")]
    #[test]
    fn mini_app_offers_survive_sse_framing_before_completion_with_exact_host() {
        use koru_ai_core::{ProfileId, Timestamp, mini_apps};
        use koru_ai_wire::PublicAiEvent;
        let attempt_id = InferenceAttemptId::new();
        let chat_id = ChatId::new();
        let profile_id = ProfileId::new();
        let invocation_id = ToolInvocationId::new();
        let host: mini_apps::HostContext = serde_json::from_value(serde_json::json!({
            "renderer_id":"20000000-0000-4000-8000-000000000001",
            "request_id":"20000000-0000-4000-8000-000000000002",
            "workspace_id":"20000000-0000-4000-8000-000000000003",
            "refinement":{"tab_id":7,"surface_id":"20000000-0000-4000-8000-000000000004","base_revision":11}
        })).unwrap();
        let declaration = mini_apps::Declaration::parse(mini_apps::FIXTURE.as_bytes()).unwrap();
        let update = mini_apps::UpdateEnvelope::from_value(&serde_json::json!({
            "version":"1.0","updateComponents":{"surfaceId":host.refinement.unwrap().surface_name(),"components":[{
                "id":"root","component":"TaskDocument","children":["selector","tasks","search","document"],"arrangement":"document-first"
            }]}
        })).unwrap();
        let events = [
            PublicAiEvent::MiniAppCreated {
                attempt_id,
                chat_id,
                profile_id,
                invocation_id,
                call_id: "create-call".into(),
                host,
                envelope: declaration.envelope,
            },
            PublicAiEvent::MiniAppUpdated {
                attempt_id,
                chat_id,
                profile_id,
                invocation_id,
                call_id: "update-call".into(),
                host,
                envelope: update,
            },
            PublicAiEvent::Completed {
                attempt_id,
                stop_reason: None,
                at: Timestamp::now(),
            },
        ];
        let mut wire = String::from(
            ": keep-alive\n\nevent: event\ndata: {\"version\":1,\"sequence\":0,\"event\":{\"type\":\"future_signal\"}}\n\n",
        );
        let expected: Vec<_> = events
            .into_iter()
            .enumerate()
            .map(|(index, event)| StreamEvent {
                version: koru_ai_wire::AI_STREAM_VERSION,
                sequence: index as u64 + 1,
                event,
            })
            .collect();
        for event in &expected {
            wire.push_str(&format!(
                "event: event\ndata: {}\n\n",
                serde_json::to_string(event).unwrap()
            ));
        }
        // These are the production frame reader and decoder used by
        // AiEventStream; the in-memory reader opens no HTTP service.
        let mut reader = std::io::Cursor::new(wire.as_bytes());
        let mut received = Vec::new();
        while let Some((name, data)) = read_sse_frame(&mut reader).unwrap() {
            assert_eq!(name, "event");
            if let Some(event) = decode_ai_event(&data).unwrap() {
                received.push(event);
            }
        }
        assert_eq!(received, expected);
    }

    /// O128: the "Needed you" closing event reaches the chat as a terminal
    /// event, a reason this client does not know reads as none, and an older
    /// client (one that does not list the type) skips it like any other
    /// additive variant.
    #[cfg(feature = "ai")]
    #[test]
    fn a_needed_you_closing_event_reaches_the_chat() {
        let attempt = InferenceAttemptId::new();
        for (reason, expected) in [
            (
                r#","reason":"declined""#,
                Some(koru_ai_wire::NeededYouReason::Declined),
            ),
            (r#","reason":"from_a_newer_server""#, None),
            ("", None),
        ] {
            let frame = format!(
                r#"{{"version":1,"sequence":3,"event":{{"type":"needed_you","attempt_id":"{attempt}"{reason},"at":1}}}}"#
            );
            let event = decode_ai_event(&frame).unwrap().unwrap();
            assert!(event.event.is_terminal());
            assert_eq!(
                event.event,
                koru_ai_wire::PublicAiEvent::NeededYou {
                    attempt_id: attempt,
                    reason: expected,
                    at: koru_ai_core::Timestamp::from_millis(1),
                }
            );
        }
    }

    #[cfg(feature = "ai")]
    #[test]
    fn a_notice_reaches_the_chat() {
        let attempt = InferenceAttemptId::new();
        let notice = format!(
            r#"{{"version":1,"sequence":2,"event":{{"type":"notice","attempt_id":"{attempt}","notice":"images_as_files","at":1}}}}"#
        );
        let event = decode_ai_event(&notice).unwrap().unwrap();
        assert!(matches!(
            event.event,
            koru_ai_wire::PublicAiEvent::Notice {
                notice: koru_ai_core::AttemptNotice::ImagesAsFiles,
                ..
            }
        ));
    }
}
