// SPDX-License-Identifier: MPL-2.0

//! Koru's MCP surface.
//!
//! The handler depends on [`Backend`], not local discovery. The desktop
//! adapter below supplies one local principal; a future Koru Cloud adapter can
//! supply tenant, authenticated principal and scopes per request without
//! changing a tool or exposing a cloud listener from this crate.

use std::{
    collections::{HashMap, HashSet},
    future::Future,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use rmcp::{
    ServerHandler,
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{
        Annotations, CallToolResult, ErrorData, ListResourceTemplatesResult, ListResourcesResult,
        ReadResourceRequestParams, ReadResourceResponse, Resource, ResourceTemplate, Role,
        ServerCapabilities, ServerConfig,
    },
    schemars, tool, tool_handler, tool_router,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use koru_api_client::Client;
use koru_core::{
    Attr, AttrValue, AttributeDefinition, Content, DocRef, DocumentId as CoreDocumentId,
    DocumentReference, Heading, Kind, Node, NodeId, Parent, ProfileId as CoreProfileId, Ref,
    SystemDoc, TagId, WorkspaceDoc, WorkspaceId as CoreWorkspaceId,
    time::{DateOnly, FloatingDateTime, TimeZoneName, ZonedDateTime},
};
use koru_store_core::ids::{
    DocumentId as StoreDocumentId, HistoryEntryId, WorkspaceId as StoreWorkspaceId,
};
use koru_store_core::model::{Blob, DocumentEntry, Scope, Workspace};
use koru_store_wire::attributes::DueFilter;
use koru_store_wire::search::{
    AttrFilter, AttrOp, LifecycleFilter, SearchQuery, SearchRequest, SearchSort,
};
use koru_store_wire::tasks::{
    LifecycleFilter as TaskLifecycleFilter, MAX_LIMIT as TASK_MAX_LIMIT, TaskQuery,
    TaskQueryResponse, TaskSort,
};
use koru_store_wire::{CaptureHistory, HistoryEntry, HistoryPage, HistoryQuery, Status};
use koru_workspace::store::{StoreSession, Synced};

pub mod access;
pub mod apps;
mod attribution;
pub mod bot_service_wire;
pub mod bot_tools;
mod capabilities;
mod chat_tools;
pub mod effects;
mod external_folders;
pub use external_folders::{
    ExternalFolders, READ_NAMES as EXTERNAL_FOLDER_READ_TOOLS,
    WRITE_NAMES as EXTERNAL_FOLDER_WRITE_TOOLS,
};
/// What an [`ExternalFolders`] answers when it cannot do what was asked.
pub use koru_api_client::directory_roots::{
    PublicError as FolderError, PublicFailure as FolderFailure,
};
pub mod hosted;
pub mod relay_session;
pub mod relay_wire;
pub use access::{
    AccessResolution, AccessResolver, AccessResolverSeam, AccessRevision, PendingWorkspace,
    ResolvedAccess,
};
pub use attribution::{ACTOR_V1, ActorCreate, ActorMessage, ChangeAttribution};
pub use capabilities::{HostCapabilities, RUNG1_READ_TOOLS, RUNG1_TOOLS};
pub use chat_tools::CHAT_TOOL_NAMES;
use chat_tools::{ListChatsToolRequest, ReadChatToolRequest, SearchChatsToolRequest};
use effects::{EffectKind, Ledger, Recovery};
use revision::{hex, revision, unhex, validate_base};

mod image_upload;
mod local_ids;
mod peers;
mod published_schema;
pub mod registry;
mod revision;
mod shared_surface;
pub use shared_surface::{
    documentation_resource_templates, documentation_resources, read_documentation_resource,
    server_instructions,
};
mod mini_apps;
pub mod tasks;
/// This crate's in-memory Store. In no normal build: compiled for this crate's
/// own tests, and for another crate's only behind `test-support`.
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
mod tool_pages;
mod toolsets;
pub use image_upload::{
    DocumentClaims, ImageBlobStore, ImageUploadGrant, ImageUploads, UploadScope, VerifiedImage,
    bind_loopback, grant_json, spawn_owned_upload_server, spawn_upload_server,
};
pub use registry::{
    CallerKind, Callers, CatalogSelection, HandlerFamilies, HandlerFamily, ToolSpec,
};
pub use toolsets::{Toolset, Toolsets};

pub const MODEL_RESOURCE_URI: &str = "koru://docs/model";
/// The short form: the contract's *Essentials* section on its own, what an
/// agent reads before its first mutation. The same file, one section, so it
/// cannot drift from the long form.
pub const ESSENTIALS_RESOURCE_URI: &str = "koru://docs/essentials";
/// The heading slug of that section in the contract.
const ESSENTIALS_SECTION: &str = "essentials";
/// Where a release installs the model contract, under its data directory.
/// `koru_update::RELEASE_DOCUMENTS` names the same path; it is append-only,
/// so this never moves.
const MODEL_DOCUMENT_PATH: &str = "docs/mcp/README.md";
/// Where the contract's source lives in the repository, relative to the
/// workspace root: beside this crate, so the tree builds and tests without
/// the `docs/` checkout. The release packager copies it to
/// [`MODEL_DOCUMENT_PATH`].
const MODEL_DOCUMENT_SOURCE: &str = "crates/koru-mcp-server/MCP.md";
const MODEL_DOCUMENT_MIME: &str = "text/markdown";

/// Locate the public MCP contract without making it part of the executable.
///
/// A release carries `docs/mcp/README.md` beside the executables. During development,
/// walking up from `target/{profile}` reaches the repository's source,
/// `crates/koru-mcp-server/MCP.md`, so editing the guide takes effect on the
/// next resource read without rebuilding.
fn model_document_path() -> Result<PathBuf, ToolError> {
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(parent) = exe.parent()
    {
        // The first candidate is the released layout: docs/ beside the exes
        // on Windows, and the bundle's Resources/ on macOS, where codesign's
        // seal keeps data out of Contents/MacOS.
        candidates.push(parent.join(MODEL_DOCUMENT_PATH));
        if let Some(contents) = parent.parent() {
            candidates.push(contents.join("Resources").join(MODEL_DOCUMENT_PATH));
        }
        candidates.extend(
            parent
                .ancestors()
                .take(6)
                .filter(|root| root.join("crates/koru-mcp-server/Cargo.toml").is_file())
                .map(|root| root.join(MODEL_DOCUMENT_SOURCE)),
        );
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.extend(
            cwd.ancestors()
                .take(6)
                .filter(|root| root.join("crates/koru-mcp-server/Cargo.toml").is_file())
                .map(|root| root.join(MODEL_DOCUMENT_SOURCE)),
        );
    }
    candidates.dedup();
    candidates
        .into_iter()
        .find(|path| path.is_file())
        .ok_or_else(|| ToolError {
            code: "documentation_missing".into(),
            message: format!(
                "{MODEL_DOCUMENT_PATH} is missing; reinstall Koru or rebuild the release package"
            ),
            details: Some(json!({ "uri": MODEL_RESOURCE_URI })),
        })
}

fn read_model_document() -> Result<String, ToolError> {
    let path = model_document_path()?;
    std::fs::read_to_string(&path).map_err(|error| ToolError {
        code: "documentation_failed".into(),
        message: format!("could not read {}: {error}", path.display()),
        details: Some(json!({ "uri": MODEL_RESOURCE_URI })),
    })
}

/// Fail a host startup early when a release omitted its public MCP contract,
/// or when its *Essentials* section is gone — the short form is served from
/// it, so a contract without it would answer `koru://docs/essentials` with an
/// error at the first mutation.
pub fn verify_model_documentation() -> Result<(), ToolError> {
    let guide = read_model_document()?;
    section_of(&guide, ESSENTIALS_SECTION)
        .map(|_| ())
        .ok_or_else(|| ToolError {
            code: "documentation_missing".into(),
            message: format!("{MODEL_DOCUMENT_SOURCE} has no `## Essentials` section"),
            details: Some(json!({ "uri": ESSENTIALS_RESOURCE_URI })),
        })
}

/// GitHub's slug for a heading: lower case, punctuation dropped, each run of
/// whitespace one `-`. `## Preconditions, history, and durability` is
/// `preconditions-history-and-durability`; a slug a reader typed is folded
/// the same way, so either spelling of a heading finds it.
fn heading_slug(heading: &str) -> String {
    let mut slug = String::new();
    for character in heading.trim().chars() {
        if character.is_alphanumeric() {
            slug.extend(character.to_lowercase());
        } else if character == '-' || character == '_' {
            slug.push(character);
        } else if character.is_whitespace() && !slug.ends_with('-') && !slug.is_empty() {
            slug.push('-');
        }
    }
    slug.trim_end_matches('-').to_owned()
}

/// A `##` or `###` heading outside a fenced block, as `(level, title)`.
fn heading<'a>(line: &'a str, in_fence: &mut bool) -> Option<(usize, &'a str)> {
    if line.trim_start().starts_with("```") {
        *in_fence = !*in_fence;
        return None;
    }
    if *in_fence {
        return None;
    }
    let level = line.bytes().take_while(|byte| *byte == b'#').count();
    (2..=3)
        .contains(&level)
        .then(|| line[level..].strip_prefix(' '))
        .flatten()
        .map(|title| (level, title))
}

/// One section of the contract by heading slug: its heading line through the
/// line before the next heading of the same or a higher level, so a `##`
/// section carries its `###` children. `None` when no heading has that slug.
fn section_of(markdown: &str, slug: &str) -> Option<String> {
    let wanted = heading_slug(slug);
    let mut in_fence = false;
    let mut section: Option<(usize, String)> = None;
    for line in markdown.lines() {
        match (heading(line, &mut in_fence), &mut section) {
            (Some((level, _)), Some((open, text))) if level <= *open => {
                return Some(text.trim_end().to_owned());
            }
            (Some((level, title)), None) if heading_slug(title) == wanted => {
                section = Some((level, format!("{line}\n")));
            }
            (_, Some((_, text))) => {
                text.push_str(line);
                text.push('\n');
            }
            (_, None) => {}
        }
    }
    section.map(|(_, text)| text.trim_end().to_owned())
}

/// The `##` sections a reader can ask for, by slug, in the contract's order.
fn section_slugs(markdown: &str) -> Vec<String> {
    let mut in_fence = false;
    markdown
        .lines()
        .filter_map(|line| heading(line, &mut in_fence))
        .filter(|(level, _)| *level == 2)
        .map(|(_, title)| heading_slug(title))
        .collect()
}

/// Where one section of the contract is read as a resource:
/// `koru://docs/model/<slug>`, the same answer as `get_documentation` with
/// `section`.
const MODEL_SECTION_URI_PREFIX: &str = "koru://docs/model/";

/// The longest one-line summary the table of contents gives a section.
const SUMMARY_CHARS: usize = 200;

/// A text's size in tokens, roughly: English markdown runs about four bytes
/// a token. Enough for an agent to judge what a section costs before asking.
fn approximate_tokens(text: &str) -> usize {
    text.len().div_ceil(4)
}

/// One `##` section as the table of contents lists it.
struct TocEntry {
    slug: String,
    title: String,
    summary: String,
    tokens: usize,
    /// The slugs of its `###` children, each answerable on its own.
    subsections: Vec<String>,
}

/// The `##` sections of the contract, in order, each with the first sentence
/// of its first paragraph as its summary.
fn table_of_contents(markdown: &str) -> Vec<TocEntry> {
    let mut entries: Vec<TocEntry> = Vec::new();
    let mut in_fence = false;
    for line in markdown.lines() {
        match heading(line, &mut in_fence) {
            Some((2, title)) => {
                let slug = heading_slug(title);
                let text = section_of(markdown, &slug).unwrap_or_default();
                entries.push(TocEntry {
                    summary: section_summary(&text),
                    tokens: approximate_tokens(&text),
                    title: title.trim().to_owned(),
                    slug,
                    subsections: Vec::new(),
                });
            }
            Some((_, title)) => {
                if let Some(entry) = entries.last_mut() {
                    entry.subsections.push(heading_slug(title));
                }
            }
            None => {}
        }
    }
    entries
}

/// A section's one line: the first sentence of the paragraph under its
/// heading, with the markdown that reads badly inline — bold, link targets —
/// taken out, and cut at [`SUMMARY_CHARS`] on a word.
fn section_summary(section: &str) -> String {
    let paragraph: Vec<&str> = section
        .lines()
        .skip(1)
        .skip_while(|line| line.trim().is_empty())
        .take_while(|line| !line.trim().is_empty())
        .map(str::trim)
        .collect();
    let joined = paragraph.join(" ");
    let plain = strip_inline_markdown(joined.trim_start_matches("- "));
    let sentence = first_sentence(&plain).trim_end_matches(':').trim();
    if sentence.chars().count() <= SUMMARY_CHARS {
        return sentence.to_owned();
    }
    let cut: String = sentence.chars().take(SUMMARY_CHARS).collect();
    let cut = cut.rsplit_once(' ').map_or(cut.as_str(), |(head, _)| head);
    format!("{}…", cut.trim_end_matches([',', ';', ':']))
}

/// `**bold**` loses its stars and `[label](target)` becomes `label`.
fn strip_inline_markdown(text: &str) -> String {
    let text = text.replace("**", "");
    let mut out = String::with_capacity(text.len());
    let mut rest = text.as_str();
    while let Some(open) = rest.find('[') {
        let after = &rest[open + 1..];
        let link = after.find("](").and_then(|close| {
            after[close + 2..]
                .find(')')
                .map(|end| (close, close + 2 + end))
        });
        match link {
            Some((close, end)) => {
                out.push_str(&rest[..open]);
                out.push_str(&after[..close]);
                rest = &after[end + 1..];
            }
            None => {
                out.push_str(&rest[..=open]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Up to and including the first `.`, `!` or `?` that ends a sentence:
/// outside backticks, followed by a space or the end, and not `e.g.`/`i.e.`.
fn first_sentence(text: &str) -> &str {
    let mut in_code = false;
    for (index, character) in text.char_indices() {
        match character {
            '`' => in_code = !in_code,
            '.' | '!' | '?' if !in_code => {
                let end = index + character.len_utf8();
                let ends = text[end..].chars().next().is_none_or(char::is_whitespace);
                let abbreviation = text[..end].ends_with("e.g.") || text[..end].ends_with("i.e.");
                if ends && !abbreviation {
                    return &text[..end];
                }
            }
            _ => {}
        }
    }
    text
}

/// What `koru://docs/model` answers with no section: every `##` section's
/// slug, title, summary and rough size, as markdown for the text and as
/// `sections` for a program. The whole contract is never one answer — it
/// is past 80 KB, more than some agents can take back from one tool call.
fn table_of_contents_answer(guide: &str) -> (String, Value) {
    let entries = table_of_contents(guide);
    let mut text = String::from(
        "# Koru MCP contract: contents\n\n\
         The contract is read one section at a time, never whole. Read `essentials` \
         before the first mutation. Fetch any section by its slug: \
         get_documentation({\"section\":\"<slug>\"}), or the resource \
         koru://docs/model/<slug>. A `###` slug listed under a section answers \
         on its own too. Sizes are approximate tokens.\n\n",
    );
    for entry in &entries {
        text.push_str(&format!(
            "- `{}` ({}, ~{} tokens): {}",
            entry.slug, entry.title, entry.tokens, entry.summary
        ));
        if !entry.subsections.is_empty() {
            let children: Vec<String> = entry
                .subsections
                .iter()
                .map(|slug| format!("`{slug}`"))
                .collect();
            text.push_str(&format!(" Also: {}.", children.join(", ")));
        }
        text.push('\n');
    }
    let sections = entries
        .iter()
        .map(|entry| {
            json!({
                "slug": entry.slug,
                "title": entry.title,
                "summary": entry.summary,
                "tokens": entry.tokens,
                "subsections": entry.subsections,
            })
        })
        .collect();
    (text.trim_end().to_owned(), Value::Array(sections))
}

/// What `get_documentation` and `resources/read` answer: `{uri, mime_type,
/// section?, text}`, the text being the Essentials, one section of the
/// contract by slug, or — for `koru://docs/model` with no section — its
/// table of contents, which also carries `sections`. `koru://docs/model/<slug>`
/// is the same as `koru://docs/model` with `section`.
fn documentation(uri: &str, section: Option<&str>) -> Result<Value, ToolError> {
    let (uri, section) = match uri.strip_prefix(MODEL_SECTION_URI_PREFIX) {
        Some(slug) if section.is_some_and(|wanted| heading_slug(wanted) != heading_slug(slug)) => {
            return Err(ToolError::invalid(format!(
                "{uri} names a section already; send section only with koru://docs/model"
            )));
        }
        Some(slug) => (MODEL_RESOURCE_URI, Some(slug)),
        None => (uri, section),
    };
    let guide = read_model_document()?;
    let (section, text) = match (uri, section) {
        (ESSENTIALS_RESOURCE_URI, None) => (
            None,
            section_of(&guide, ESSENTIALS_SECTION).ok_or_else(|| ToolError {
                code: "documentation_missing".into(),
                message: format!("{MODEL_DOCUMENT_SOURCE} has no `## Essentials` section"),
                details: Some(json!({ "uri": ESSENTIALS_RESOURCE_URI })),
            })?,
        ),
        (ESSENTIALS_RESOURCE_URI, Some(_)) => {
            return Err(ToolError::invalid(
                "koru://docs/essentials is one section already; section applies to koru://docs/model",
            ));
        }
        (MODEL_RESOURCE_URI, None) => {
            let (text, sections) = table_of_contents_answer(&guide);
            return Ok(json!({
                "uri": uri,
                "mime_type": MODEL_DOCUMENT_MIME,
                "section": null,
                "text": text,
                "sections": sections,
            }));
        }
        (MODEL_RESOURCE_URI, Some(wanted)) => {
            let slug = heading_slug(wanted);
            let text = section_of(&guide, &slug).ok_or_else(|| ToolError {
                code: "documentation_section_not_found".into(),
                message: format!("koru://docs/model has no section {wanted:?}"),
                details: Some(json!({
                    "uri": MODEL_RESOURCE_URI,
                    "section": wanted,
                    "sections": section_slugs(&guide),
                })),
            })?;
            (Some(slug), text)
        }
        (other, _) => {
            return Err(ToolError {
                code: "documentation_not_found".into(),
                message: format!("unknown Koru documentation URI: {other}"),
                details: Some(json!({ "uri": other })),
            });
        }
    };
    Ok(json!({
        "uri": uri,
        "mime_type": MODEL_DOCUMENT_MIME,
        "section": section,
        "text": text,
    }))
}

fn essentials_resource() -> Resource {
    Resource::new(ESSENTIALS_RESOURCE_URI, "koru-essentials")
        .with_title("Koru in brief: read, create and edit documents correctly")
        .with_description(
            "The short form of the contract. Read before the first mutation; koru://docs/model lists every other section.",
        )
        .with_mime_type(MODEL_DOCUMENT_MIME)
        .with_annotations(
            Annotations::default()
                .with_audience(vec![Role::Assistant])
                .with_priority(1.0),
        )
}

fn model_resource() -> Resource {
    Resource::new(MODEL_RESOURCE_URI, "koru-model")
        .with_title("Koru document model and editing contract: contents")
        .with_description(
            "The contract's table of contents: each section's slug, summary and size in tokens. Read a section as koru://docs/model/<slug>; the contract is never served whole. Covers Koru's typed tree, identities, ordering, inline objects, preconditions, history, and cross-document semantics.",
        )
        .with_mime_type(MODEL_DOCUMENT_MIME)
        .with_annotations(
            Annotations::default()
                .with_audience(vec![Role::Assistant])
                .with_priority(1.0),
        )
}

/// One section of the contract by slug, as `koru://docs/model` lists them.
fn model_section_template() -> ResourceTemplate {
    ResourceTemplate::new(
        format!("{MODEL_SECTION_URI_PREFIX}{{section}}"),
        "koru-model-section",
    )
    .with_title("One section of the Koru document model contract")
    .with_description(
        "One section of the contract, by the slug koru://docs/model lists, with its ### children.",
    )
    .with_mime_type(MODEL_DOCUMENT_MIME)
}

#[derive(Clone, Debug)]
pub struct RequestContext {
    pub tenant: String,
    pub principal: String,
    pub scopes: Vec<String>,
    pub workspace_access: WorkspaceAccess,
    pub chat_tools: ChatToolAccess,
    /// Which tools this host serves at all, checked before anything else.
    /// Local hosts serve [`HostCapabilities::All`].
    pub capabilities: HostCapabilities,
    /// Who every commit this call makes is attributed to: the app connection
    /// a hosted call came through, written as `actor/1`
    /// (`contracts/connector-attribution-v1.md`). `None` on every local host,
    /// whose commits carry no message.
    pub attribution: Option<ChangeAttribution>,
    /// Hosted `add_image` and `replace_image` refuse until this is set. Local
    /// hosts leave it empty: a claim never blocks a device.
    pub document_claims: DocumentClaimGate,
    /// What `workspace_access` was resolved under, when a hosted host admitted
    /// this call (root-catalog Plan 3.3). Opaque here; the resolver reads it.
    /// `None` on every local host.
    pub access_revision: Option<AccessRevision>,
    /// Re-resolves `workspace_access` between admission and execution
    /// ([`access`]): asked before each tool that needs a content scope. Empty
    /// on every local host, whose access is `All` and never moves.
    pub access_resolver: AccessResolverSeam,
    /// Display-only label identifying the external MCP client that invoked a
    /// Person Bot tool (for example `"External · Claude Code"`). `None` for
    /// Koru's own in-app chat and non-relay callers.
    pub external_sender: Option<String>,
}

/// Optional hosted claim check. `Debug` does not print the gate.
#[derive(Clone, Default)]
pub struct DocumentClaimGate(Option<Arc<dyn DocumentClaims>>);

impl std::fmt::Debug for DocumentClaimGate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_some() {
            "DocumentClaimGate(set)"
        } else {
            "DocumentClaimGate(none)"
        })
    }
}

impl DocumentClaimGate {
    fn enforce(
        &self,
        workspace_id: &str,
        document_id: &str,
        claim_ids: &[String],
    ) -> Result<(), ToolError> {
        match &self.0 {
            Some(gate) => gate.enforce(workspace_id, document_id, claim_ids),
            None => Err(image_upload::claims_unavailable()),
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ChatToolAccess {
    Denied,
    Bridge,
}

/// Which workspaces one tool caller may observe or change.
///
/// `All` is reserved for the existing trusted local MCP bridge. Product
/// callers such as Koru AI use `Selected`, where an empty set deliberately
/// means no access. Keeping that distinction explicit prevents an empty AI
/// grant from inheriting Store search's ordinary "all workspaces" meaning.
#[derive(Clone, Debug)]
pub enum WorkspaceAccess {
    All,
    Selected(Arc<HashSet<StoreWorkspaceId>>),
}

impl WorkspaceAccess {
    pub fn selected(workspaces: impl IntoIterator<Item = StoreWorkspaceId>) -> Self {
        Self::Selected(Arc::new(workspaces.into_iter().collect()))
    }

    fn allows(&self, workspace: StoreWorkspaceId) -> bool {
        match self {
            Self::All => true,
            Self::Selected(workspaces) => workspaces.contains(&workspace),
        }
    }

    fn selected_ids(&self) -> Option<&HashSet<StoreWorkspaceId>> {
        match self {
            Self::All => None,
            Self::Selected(workspaces) => Some(workspaces),
        }
    }
}

impl RequestContext {
    pub fn local() -> Self {
        Self {
            tenant: "local".into(),
            principal: "desktop-user".into(),
            scopes: vec!["read_documents".into(), "edit_documents".into()],
            workspace_access: WorkspaceAccess::All,
            chat_tools: ChatToolAccess::Bridge,
            capabilities: HostCapabilities::All,
            attribution: None,
            document_claims: DocumentClaimGate::default(),
            access_revision: None,
            access_resolver: AccessResolverSeam::default(),
            external_sender: None,
        }
    }

    /// Local desktop person context isolated to one supervised MCP relay
    /// session so per-session upload grants cannot cross relay sessions.
    pub fn local_for_session(session_id: uuid::Uuid) -> Self {
        let mut ctx = Self::local();
        ctx.principal = format!("desktop-user:{session_id}");
        ctx
    }

    /// Build a context whose workspace authority is explicit and deny-by-default.
    pub fn selected(
        tenant: impl Into<String>,
        principal: impl Into<String>,
        scopes: impl IntoIterator<Item = Scope>,
        workspaces: impl IntoIterator<Item = StoreWorkspaceId>,
    ) -> Self {
        Self {
            tenant: tenant.into(),
            principal: principal.into(),
            scopes: scopes
                .into_iter()
                .map(|scope| scope.as_str().to_owned())
                .collect(),
            workspace_access: WorkspaceAccess::selected(workspaces),
            chat_tools: ChatToolAccess::Denied,
            capabilities: HostCapabilities::All,
            attribution: None,
            document_claims: DocumentClaimGate::default(),
            access_revision: None,
            access_resolver: AccessResolverSeam::default(),
            external_sender: None,
        }
    }

    /// The same context, serving only `capabilities`' tools.
    pub fn with_capabilities(mut self, capabilities: HostCapabilities) -> Self {
        self.capabilities = capabilities;
        self
    }

    /// The same context, attributing every commit it makes to `attribution`.
    pub fn with_attribution(mut self, attribution: ChangeAttribution) -> Self {
        self.attribution = Some(attribution);
        self
    }

    /// Install the hosted claim check `add_image` and `replace_image` require.
    /// A device never calls it. The hosted worker sets this to the same check
    /// it already runs for `edit_document`.
    pub fn with_document_claims(mut self, claims: Arc<dyn DocumentClaims>) -> Self {
        self.document_claims = DocumentClaimGate(Some(claims));
        self
    }

    /// Install the hosted access resolver ([`access`]), with the revision
    /// `workspace_access` was admitted under. Before each tool that needs a
    /// content scope the executor asks `resolver` whether that access still
    /// holds and runs the call under what it answers. A device never calls
    /// this.
    pub fn with_access_resolver(
        mut self,
        revision: AccessRevision,
        resolver: Arc<dyn AccessResolver>,
    ) -> Self {
        self.access_revision = Some(revision);
        self.access_resolver = AccessResolverSeam(Some(resolver));
        self
    }

    fn has_scope(&self, required: Scope) -> bool {
        self.scopes.iter().any(|scope| scope == required.as_str())
    }
}

/// The cloud seam: handlers carry explicit identity and authorization context,
/// while this release installs only [`LocalBackend`].
pub trait Backend: Send + Sync {
    fn invoke(
        &self,
        context: &RequestContext,
        tool: &str,
        arguments: Value,
    ) -> Result<Value, ToolError>;
    fn doctor(&self) -> Result<Value, ToolError>;
}

/// Typed, transport-free Store operations needed by the shared workspace-tool
/// implementation. The desktop MCP bridge uses its existing local client;
/// embedded product hosts implement this port over their bounded Store worker.
pub trait EmbeddedStore: Send + Sync {
    /// Targeted current workspace metadata under the host's authority check.
    fn workspace(&self, _workspace: StoreWorkspaceId) -> Result<Workspace, ToolError> {
        Err(native::unavailable())
    }
    /// Targeted live metadata including ancestor Trash; use the Store's live
    /// manifest helper, not a potentially stale raw listing projection.
    fn document_entry(
        &self,
        _workspace: StoreWorkspaceId,
        _document: StoreDocumentId,
    ) -> Result<Option<DocumentEntry>, ToolError> {
        Err(native::unavailable())
    }

    /// Trusted embedded-only proof; ordinary HTTP stores do not emulate it.
    fn creation_origin(
        &self,
        _workspace: StoreWorkspaceId,
        _document: StoreDocumentId,
    ) -> Result<koru_store_core::CreationOriginLookup, ToolError> {
        Err(native::unavailable())
    }
    /// Refused proves the effect was not entered. Once seed/publication starts,
    /// an unproven failure must remain Unconfirmed, including transport timeout.
    fn seed_document_with_origin(
        &self,
        _request: EmbeddedSeedDocument,
        _identity: native::NativeStoreIdentity,
    ) -> Result<koru_store_core::ProvenSeededCreation, native::NativeWriteError> {
        Err(native::NativeWriteError::Refused(native::unavailable()))
    }
    /// Preserve the Store's typed preflight versus effect-bearing failure stage.
    fn persist_update_at_version(
        &self,
        _workspace: StoreWorkspaceId,
        _document: StoreDocumentId,
        _expected_version: Vec<u8>,
        _update: Vec<u8>,
        _identity: native::NativeStoreIdentity,
        _request_fingerprint: [u8; 32],
    ) -> Result<koru_store_core::ports::DocumentVersion, native::NativeWriteError> {
        Err(native::NativeWriteError::Refused(native::unavailable()))
    }
    fn retain_creation_version(
        &self,
        _workspace: StoreWorkspaceId,
        _identity: native::NativeStoreIdentity,
        _request_hash: String,
    ) -> Result<koru_store_core::ports::DocumentVersion, ToolError> {
        Err(native::unavailable())
    }

    fn workspaces(&self) -> Result<Vec<Workspace>, ToolError>;
    fn documents(&self, workspace: StoreWorkspaceId) -> Result<Vec<DocumentEntry>, ToolError>;
    /// Whether `document` exists in `workspace`'s Trash (directly or via a
    /// trashed ancestor), used when [`Self::documents`] only returns live rows.
    fn is_trashed(
        &self,
        _workspace: StoreWorkspaceId,
        _document: StoreDocumentId,
    ) -> Result<bool, ToolError> {
        Ok(false)
    }
    fn search(
        &self,
        request: SearchRequest,
    ) -> Result<koru_store_wire::search::SearchResponse, ToolError>;
    /// The tasks query, answered from the host's read model by the one task
    /// interpretation the Store has — the page `POST /v1/tasks/query` answers.
    /// A host whose read model has not swept a workspace says so in
    /// `updating_workspaces`, never with an empty list that reads as done.
    fn query_tasks(&self, query: TaskQuery) -> Result<TaskQueryResponse, ToolError>;
    fn snapshot(
        &self,
        workspace: StoreWorkspaceId,
        document: StoreDocumentId,
    ) -> Result<Vec<u8>, ToolError>;
    /// Register an empty document. `attribution`, when given, labels the
    /// manifest commit this makes with an app connection's `actor/1` message.
    ///
    /// **Two effects in one call** when an extraction makes its destination:
    /// the empty unit and its manifest entry. A port that can save one and
    /// not the other says which with [`ToolError::with_effects`].
    fn create_document(
        &self,
        workspace: StoreWorkspaceId,
        title: String,
        kind: String,
        attribution: Option<&str>,
    ) -> Result<StoreDocumentId, ToolError>;
    /// The workspace manifest's document id, which names the `manifest`
    /// effect in a mutating call's outcome. Asked only when a call has to
    /// report one.
    fn manifest_id(&self, workspace: StoreWorkspaceId) -> Result<StoreDocumentId, ToolError>;
    /// The one note a file carries, creating it when it has none.
    ///
    /// Idempotent, like the store operation it ports: the boolean answers
    /// whether this call created the note or the file already had one.
    fn ensure_file_note(
        &self,
        workspace: StoreWorkspaceId,
        file: StoreDocumentId,
    ) -> Result<(StoreDocumentId, bool), ToolError>;
    fn seed_document(
        &self,
        request: EmbeddedSeedDocument,
    ) -> Result<EmbeddedSeededDocument, ToolError>;
    /// Keep one update of one unit: one effect. `Ok` means it is durable; an
    /// error means it is not, unless its code is
    /// [`effects::SAVE_STATUS_UNKNOWN`] — submitted and never confirmed
    /// ([`effects`]).
    fn persist_update(
        &self,
        workspace: StoreWorkspaceId,
        document: StoreDocumentId,
        update: Vec<u8>,
    ) -> Result<(), ToolError>;
    fn capture_history(
        &self,
        workspace: StoreWorkspaceId,
        document: StoreDocumentId,
        request: CaptureHistory,
    ) -> Result<HistoryEntry, ToolError>;
    fn history(
        &self,
        workspace: StoreWorkspaceId,
        document: StoreDocumentId,
        query: HistoryQuery,
    ) -> Result<HistoryPage, ToolError>;
    fn history_snapshot(
        &self,
        workspace: StoreWorkspaceId,
        entry: HistoryEntryId,
    ) -> Result<Vec<u8>, ToolError>;
    fn blobs(&self, workspace: StoreWorkspaceId) -> Result<Vec<Blob>, ToolError>;
    fn get_blob(
        &self,
        workspace: StoreWorkspaceId,
        hash: koru_store_core::model::BlobHash,
    ) -> Result<Vec<u8>, ToolError>;
    /// Keep `bytes` in the workspace's blob store. Only the bridge's own store
    /// client can; an in-process store that cannot says so, and `add_image`
    /// answers that rather than pretending.
    fn put_blob(
        &self,
        _workspace: StoreWorkspaceId,
        _bytes: Vec<u8>,
        _mime: &str,
        _filename: Option<&str>,
    ) -> Result<Blob, ToolError> {
        Err(ToolError::invalid(
            "this store cannot keep image bytes; use the desktop bridge",
        ))
    }
    /// Mint an image upload whose bytes will be `PUT` out of band. The default
    /// is the hosted gap: this crate does not accept those bytes for an
    /// in-process replica. The hosted worker overrides it and returns a URL on
    /// its own origin.
    fn create_image_upload(
        &self,
        _workspace: StoreWorkspaceId,
        _tenant: &str,
        _principal: &str,
        _filename: Option<&str>,
    ) -> Result<ImageUploadGrant, ToolError> {
        Err(image_upload::image_upload_unavailable())
    }
    /// The completed upload for this tenant, principal and workspace.
    fn verified_image_upload(
        &self,
        _workspace: StoreWorkspaceId,
        _tenant: &str,
        _principal: &str,
        _upload_id: &str,
    ) -> Result<VerifiedImage, ToolError> {
        Err(image_upload::image_upload_unavailable())
    }
    fn status(&self) -> Result<Status, ToolError>;
}

/// A created document, as [`EmbeddedStore::seed_document`] is asked to keep
/// it: its content first, then its manifest entry — **two effects in one
/// call**, which a port that can save one and not the other reports with
/// [`ToolError::with_effects`].
pub struct EmbeddedSeedDocument {
    pub workspace: StoreWorkspaceId,
    pub title: String,
    pub kind: String,
    pub parent: Option<StoreDocumentId>,
    pub index: Option<usize>,
    pub idempotency_key: String,
    pub request_hash: String,
    pub initial_update: Vec<u8>,
    /// The app connection's `actor/1` message for the manifest entry's commit;
    /// `None` on a local host. The content's own commits already carry theirs.
    pub attribution: Option<String>,
}

pub struct EmbeddedSeededDocument {
    pub id: StoreDocumentId,
    pub initial_update: Vec<u8>,
    pub replayed: bool,
}

/// Provider-neutral safety metadata published by the shared workspace catalog.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolSafety {
    pub read_only: bool,
    pub destructive: bool,
    pub idempotent: bool,
    pub open_world: bool,
}

/// One transport-neutral tool contract.
///
/// MCP converts these values to its protocol objects; Koru AI sends the same
/// names and schemas to providers without exposing rmcp or provider SDK types
/// to its core model.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorkspaceTool {
    pub name: String,
    pub title: String,
    pub description: String,
    pub input_schema: Value,
    pub output_schema: Value,
    pub safety: ToolSafety,
}

use registry::{ToolDomain, WorkspaceTarget, filter_workspaces, tool_policy};

/// The shared authorization and execution boundary used by MCP and Koru AI.
#[derive(Clone)]
pub struct WorkspaceToolExecutor {
    backend: Arc<dyn Backend>,
}

impl WorkspaceToolExecutor {
    pub fn new(backend: Arc<dyn Backend>) -> Self {
        Self { backend }
    }

    pub fn invoke(
        &self,
        context: &RequestContext,
        tool: &str,
        mut arguments: Value,
    ) -> Result<Value, ToolError> {
        // **Capabilities first**: a tool this host does not serve is refused
        // before its scope, its workspace or the backend is consulted.
        if let Some(refusal) = context.capabilities.refusal(tool) {
            return Err(refusal);
        }
        let policy = tool_policy(tool).ok_or_else(|| ToolError::invalid("unknown tool"))?;
        if policy.domain == ToolDomain::Chat && context.chat_tools == ChatToolAccess::Denied {
            return Err(ToolError::permission_denied(
                "this principal is not allowed to access chat tools",
            )
            .with_details(json!({ "tool": tool })));
        }
        if let Some(required) = policy.scope
            && !context.has_scope(required)
        {
            return Err(ToolError::permission_denied(
                "this principal does not have the required Koru scope",
            )
            .with_details(json!({
                "tool": tool,
                "required_scope": required.as_str(),
            })));
        }

        // **Re-resolve between admission and execution** (root-catalog §7.4):
        // a hosted session's set follows current placement, so the access this
        // call runs under is asked for now, not at admission. A tool that needs
        // no content scope — `get_documentation` — is answered without it.
        let current = if policy.scope.is_some() {
            context.access_resolver.current(
                tool,
                &context.workspace_access,
                context.access_revision.as_ref(),
            )?
        } else {
            access::CurrentAccess::admitted(&context.workspace_access)
        };

        match policy.workspace {
            WorkspaceTarget::None => {}
            WorkspaceTarget::List => {}
            WorkspaceTarget::One => {
                let raw = arguments
                    .get("workspace_id")
                    .and_then(Value::as_str)
                    .ok_or_else(|| ToolError::invalid("workspace_id is required"))?;
                let workspace = workspace(raw)?;
                // Undecided is answered before denied: a Workspace whose
                // placement is still being projected is neither.
                if let Some(pending) = current.pending_for(workspace) {
                    return Err(access::pending(tool, raw, pending));
                }
                if !current.access.allows(workspace) {
                    return Err(ToolError::permission_denied(
                        "this chat is not allowed to access that workspace",
                    )
                    .with_details(json!({ "tool": tool, "workspace_id": raw })));
                }
            }
            WorkspaceTarget::Scoped(_) => {
                let requested = arguments
                    .get("workspace_ids")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
                    .map(|value| {
                        value
                            .as_str()
                            .ok_or_else(|| {
                                ToolError::invalid("every workspace_id must be a UUID string")
                            })
                            .and_then(workspace)
                    })
                    .collect::<Result<Vec<_>, _>>()?;

                if let Some(selected) = current.access.selected_ids() {
                    let authorized = if requested.is_empty() {
                        selected.iter().copied().collect::<Vec<_>>()
                    } else {
                        requested
                            .into_iter()
                            .filter(|workspace| selected.contains(workspace))
                            .collect::<Vec<_>>()
                    };
                    if authorized.is_empty() {
                        let WorkspaceTarget::Scoped(empty) = policy.workspace else {
                            unreachable!("this arm is only reached for a scoped target")
                        };
                        return Ok(empty());
                    }
                    let object = arguments
                        .as_object_mut()
                        .ok_or_else(|| ToolError::invalid("tool arguments must be an object"))?;
                    object.insert(
                        "workspace_ids".into(),
                        json!(
                            authorized
                                .into_iter()
                                .map(|workspace| workspace.to_storage())
                                .collect::<Vec<_>>()
                        ),
                    );
                }
            }
        }

        if matches!(tool, "add_image" | "replace_image") && !context.capabilities.is_device() {
            let claim_ids = claim_id_list(&arguments);
            let workspace_id = arguments
                .get("workspace_id")
                .and_then(Value::as_str)
                .unwrap_or("");
            let document_id = arguments
                .get("document_id")
                .and_then(Value::as_str)
                .unwrap_or("");
            if workspace_id.is_empty() || document_id.is_empty() {
                return Err(ToolError::invalid(
                    "workspace_id and document_id are required",
                ));
            }
            context
                .document_claims
                .enforce(workspace_id, document_id, &claim_ids)?;
        }
        if context.capabilities.is_device() || !hosted::CLAIMING_TOOLS.contains(&tool) {
            if let Some(object) = arguments.as_object_mut() {
                object.remove("claim_ids");
            }
        }

        let result = if tool == "get_documentation" {
            let request: DocumentationRequest = from(arguments)?;
            documentation(request.uri(), request.section.as_deref())?
        } else {
            self.backend.invoke(context, tool, arguments)?
        };

        if matches!(policy.workspace, WorkspaceTarget::List) {
            filter_workspaces(result, &current.access)
        } else {
            Ok(result)
        }
    }

    pub fn doctor(&self) -> Result<Value, ToolError> {
        self.backend.doctor()
    }
}

fn claim_id_list(arguments: &Value) -> Vec<String> {
    arguments
        .get("claim_ids")
        .and_then(Value::as_array)
        .map(|ids| {
            ids.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

#[derive(Debug)]
pub struct ToolError {
    pub code: String,
    pub message: String,
    pub details: Option<Value>,
}

impl ToolError {
    fn invalid(message: impl Into<String>) -> Self {
        Self {
            code: "invalid_request".into(),
            message: message.into(),
            details: None,
        }
    }

    fn not_found(message: impl Into<String>) -> Self {
        Self {
            code: "not_found".into(),
            message: message.into(),
            details: None,
        }
    }

    fn in_trash(message: impl Into<String>) -> Self {
        Self {
            code: "in_trash".into(),
            message: message.into(),
            details: None,
        }
    }

    fn permission_denied(message: impl Into<String>) -> Self {
        Self {
            code: "permission_denied".into(),
            message: message.into(),
            details: None,
        }
    }

    fn with_details(mut self, details: Value) -> Self {
        self.details = Some(details);
        self
    }
}

impl std::fmt::Display for ToolError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}
impl std::error::Error for ToolError {}
impl From<koru_store_core::errors::Error> for ToolError {
    fn from(e: koru_store_core::errors::Error) -> Self {
        Self {
            code: e.code().as_str().into(),
            message: e.message().into(),
            details: None,
        }
    }
}
impl From<koru_core::StoreError> for ToolError {
    fn from(e: koru_core::StoreError) -> Self {
        match e {
            koru_core::StoreError::NoSuchNode(id) => {
                let node_id = id.to_storage();
                Self {
                    code: "stale_node".into(),
                    message: format!(
                        "node {node_id} no longer exists; reread the document and retry with its current node ids"
                    ),
                    details: Some(json!({"node_id": node_id, "retry":"read_document"})),
                }
            }
            // **The model is the validator, and its refusals reach the wire
            // with their own codes.** `koru_core::attributes` already decides
            // whether a value fits a key's definition — the temporal three do
            // not substitute for one another, a select token must be in its
            // options, a personal key never lands on a shared node. Folding
            // those into `document_error` would leave an agent unable to tell
            // "that key does not exist" from "that value is the wrong shape",
            // which are two different things to do next.
            koru_core::StoreError::UnknownAttribute(key) => Self {
                code: "unknown_attribute".into(),
                message: format!(
                    "{key} is not an attribute this workspace defines; read_document reports the keys a node carries"
                ),
                details: Some(json!({"key": key})),
            },
            koru_core::StoreError::AttributeRejected { key, why } => Self {
                code: "attribute_rejected".into(),
                message: format!("{key} {why}"),
                details: Some(json!({"key": key, "why": why})),
            },
            // A canonical task command pointed at something it cannot act on:
            // a kind SPEC §4 excludes, or a node that is not a task and this
            // command does not create one. The `why` is a **token**, not
            // prose, so a client can branch on it and a test can assert on it
            // ([ADR-286]).
            //
            // [ADR-286]: ../../../docs/decisions/ADR-276-300.md#adr-286-taskboundary--six-canonical-commands-own-task-state-and-every-host-is-a-thin-wrapper-around-them
            koru_core::StoreError::TaskRejected { node, why } => {
                let node_id = node.to_storage();
                Self {
                    code: "task_rejected".into(),
                    message: format!(
                        "node {node_id} cannot carry task state: {}",
                        match why {
                            koru_core::tasks::TaskRefusal::KindNotCapable =>
                                "its kind is not one a task can live on",
                            koru_core::tasks::TaskRefusal::NotATask =>
                                "it is not a task, and this operation does not make one",
                        }
                    ),
                    details: Some(json!({"node_id": node_id, "why": why.as_str()})),
                }
            }
            other => Self {
                code: "document_error".into(),
                message: other.to_string(),
                details: None,
            },
        }
    }
}
impl From<koru_core::ShapeError> for ToolError {
    fn from(e: koru_core::ShapeError) -> Self {
        Self {
            code: "invalid_node_shape".into(),
            message: e.to_string(),
            details: None,
        }
    }
}
impl From<koru_history::Error> for ToolError {
    fn from(e: koru_history::Error) -> Self {
        Self {
            code: "history_error".into(),
            message: e.to_string(),
            details: None,
        }
    }
}

/// Whether this failure means the connection is spent rather than the request
/// being wrong.
///
/// Bearer renewal is handled by `koru-store-client` before an MCP request gets
/// here. The remaining recovery is a Store process that has disappeared. A
/// `storage_failed` is deliberately **not** here: that store answered, and
/// dialling it again reaches the same store and the same disk.
fn spent(error: &koru_store_core::errors::Error) -> bool {
    use koru_store_core::errors::Code;
    matches!(error.code(), Code::StoreUnreachable)
}

fn spent_ai(error: &koru_ai_wire::Failure) -> bool {
    matches!(
        error.code.as_str(),
        "gateway_unavailable" | "unauthenticated"
    )
}

#[derive(Clone)]
pub struct LocalBackend {
    segment: String,
    root: Option<PathBuf>,
    /// The store this bridge is talking to, once it has found one.
    ///
    /// **A connection outlives nothing.** The rendezvous hands back a port the
    /// store happened to bind and a session credential minted *for that
    /// connection*, held in that process's memory — so both die with the
    /// process and a cached `Client` is worth exactly as long as the store it
    /// dialled. `koru-mcp` is a bridge an MCP host starts once and leaves
    /// running for a day; a store restarted underneath it (a rebuild, a
    /// `stop-all`, a crash) turned every remaining tool call into
    /// `store_unreachable` until somebody restarted the *bridge*, which is a
    /// thing a person has to notice and do.
    ///
    /// So it is dialled on demand and dropped the moment it is spent. Every
    /// other store client here already worked this way without anyone deciding
    /// it: `StoreSession::join` re-discovers on each call, which is why
    /// reading a document recovered while listing workspaces did not.
    client: Arc<Mutex<Option<Client>>>,
    /// **A second connection, for folders on disk** (`external_folders`):
    /// it names the two folder scopes an agent may hold and nothing else, so
    /// the main connection keeps the scopes it is given by default. Dialled
    /// on the first folder tool and dropped when spent, as `client` is.
    folders: Arc<Mutex<Option<Client>>>,
    /// **The folders on disk, for a host that is the gateway**: Koru chats
    /// and Bots run inside the process that holds them, and reach them here
    /// rather than over a connection to themselves. `None` on the bridge,
    /// which dials, and on a host with no disk.
    folder_port: Option<Arc<dyn external_folders::ExternalFolders>>,
    dialer: Option<koru_workspace::store::ClientFactory>,
    embedded: Option<Arc<dyn EmbeddedStore>>,
    /// The install's saved Loro peer this process writes on, so an edit does
    /// not add a permanent version-vector entry to the document it touches.
    peers: Arc<peers::Peers>,
    /// Completed and pending image uploads for this process. The loopback
    /// listener and the tool handlers share it. An embedded host that
    /// implements the trait methods does not read this map.
    uploads: ImageUploads,
    /// `http://127.0.0.1:port` once the loopback listener is bound. Absent
    /// until then, and absent on a host that has not mounted an upload route.
    upload_origin: Option<String>,
}

enum DocumentSession {
    Remote(StoreSession),
    Embedded {
        workspace: StoreWorkspaceId,
        document: StoreDocumentId,
        /// The version this session opened at, recorded by whoever decoded the
        /// snapshot.
        ///
        /// **`None` until [`DocumentSession::record_base`] is called**, because
        /// `join_raw` hands back bytes it deliberately has not decoded — two
        /// kinds of document arrive on that route and only the caller knows
        /// which type to open them as. `persist` refuses on `None` rather than
        /// exporting everything, which would look like it worked.
        before: Option<loro::VersionVector>,
    },
}

impl DocumentSession {
    /// Record the version an embedded session opened at, once the caller has
    /// decoded the snapshot. A no-op for a remote session, which tracks its own.
    fn record_base<T: Synced + ?Sized>(&mut self, doc: &T) {
        if let DocumentSession::Embedded { before, .. } = self {
            *before = Some(doc.version());
        }
    }

    /// Record the version an embedded session's next persist exports from,
    /// for a caller that knows it without a decoded document of the type.
    fn record_version(&mut self, version: loro::VersionVector) {
        if let DocumentSession::Embedded { before, .. } = self {
            *before = Some(version);
        }
    }

    /// Leave the room. An embedded session never joined one.
    fn leave(&self) {
        if let DocumentSession::Remote(session) = self {
            session.leave();
        }
    }
}

/// One mutating call, as every write it makes needs to know it.
struct Call<'a> {
    /// The operation id: minted per mutating call, written into every commit's
    /// attribution (`op`) and every outcome envelope.
    operation: uuid::Uuid,
    attribution: Option<&'a ChangeAttribution>,
    /// Whether this host is a device, which keeps the `mcp_before`/`mcp_after`
    /// history captures and delivers the task log. A hosted replica does
    /// neither: history is device-local, and a replica has nowhere durable to
    /// keep a log (TECHNICAL §5.5).
    device: bool,
}

impl<'a> Call<'a> {
    fn new(context: &'a RequestContext) -> Self {
        Self {
            operation: uuid::Uuid::new_v4(),
            attribution: context.attribution.as_ref(),
            device: context.capabilities.is_device(),
        }
    }

    /// The `actor/1` message for this call's commits, when it has one.
    fn message(&self) -> Option<String> {
        self.attribution
            .map(|attribution| attribution.message(self.operation))
    }

    /// Label every commit `doc` makes from now on with this call's message,
    /// while the returned subscription lives.
    fn label(&self, doc: &loro::LoroDoc) -> Option<loro::Subscription> {
        self.message()
            .map(|message| attribution::attribute_commits(doc, &message))
    }

    fn ledger(&self) -> Ledger {
        Ledger::new(self.operation)
    }
}

/// A document joined for writing by [`LocalBackend::join_for_edit`].
struct Editing {
    session: DocumentSession,
    /// The frontier the Store holds the document at, read before any id stamp
    /// was applied in memory: where every `*_before` history capture forks.
    stored: loro::Frontiers,
    /// Labels each commit on the document with the call's attribution, for as
    /// long as the edit lives.
    _attributed: Option<loro::Subscription>,
    /// This call's hold on the saved peer, released when the edit ends.
    _peer: peers::WritePeer,
}

/// The workspace system document, opened by [`LocalBackend::system_document`].
struct SystemSession {
    id: StoreDocumentId,
    session: SessionGuard,
    doc: SystemDoc,
    _attributed: Option<loro::Subscription>,
    _peer: peers::WritePeer,
}

/// Record, in memory, the workspace and the document `doc` belongs to, where
/// it does not say. **Both ids, for one reason.** The workspace is step 0 of
/// every task command's preflight; the document is the middle segment of
/// every reference minted here, and this is the only side that knows it — the
/// caller asked the store for this document *by* this id. Each stamp is
/// idempotent, so a document already carrying both is unchanged.
fn stamp_ids(
    doc: &mut WorkspaceDoc,
    workspace: StoreWorkspaceId,
    document: StoreDocumentId,
) -> Result<(), ToolError> {
    if doc.id().is_none() {
        doc.stamp_workspace_id(CoreWorkspaceId::from_uuid(workspace.as_uuid()))?;
    }
    doc.stamp_document_id(CoreDocumentId::from_uuid(document.as_uuid()))?;
    Ok(())
}

/// The refusal for a Store-made commit an app connection's call would make
/// through the desktop bridge, which cannot label it.
fn unattributable() -> ToolError {
    ToolError {
        code: "attribution_unavailable".into(),
        message: "this Store cannot attribute a connection's changes".into(),
        details: None,
    }
}

impl LocalBackend {
    /// Prepare to talk to a store, dialling one now if it is there.
    ///
    /// **Not reaching a store is not an error here.** It was, and it made the
    /// bridge exit at startup: an MCP host then reports a server that failed to
    /// launch, and the user restarts it by hand once the store is up. A bridge
    /// that starts, says `store_unreachable` while there is no store, and
    /// begins working the moment there is one asks nothing of anybody. The
    /// failure is still reported — through the first call, and through
    /// `doctor`, which is the command whose whole job is to say.
    pub fn connect(segment: impl Into<String>, root: Option<&Path>) -> Result<Self, ToolError> {
        let segment = segment.into();
        let backend = Self {
            // The same root a session's outbox resolves to, so the pool and
            // the outboxes that guard it are one directory.
            peers: peers::Peers::new(
                root.map(Path::to_path_buf)
                    .or_else(koru_channel::store_root),
            ),
            segment,
            root: root.map(Path::to_path_buf),
            client: Arc::new(Mutex::new(None)),
            folders: Arc::new(Mutex::new(None)),
            folder_port: None,
            dialer: None,
            embedded: None,
            uploads: ImageUploads::new(),
            upload_origin: None,
        };
        if let Err(error) = backend.connected() {
            tracing::warn!(
                code = %error.code,
                error = %error.message,
                "no store yet; it will be dialled again on the first call that needs one"
            );
        }
        Ok(backend)
    }

    /// Explicit internal transport injection for hermetic server tests.
    pub fn with_client_factory(dialer: koru_workspace::store::ClientFactory) -> Self {
        Self {
            segment: String::new(),
            root: None,
            client: Arc::new(Mutex::new(None)),
            folders: Arc::new(Mutex::new(None)),
            folder_port: None,
            dialer: Some(dialer),
            embedded: None,
            peers: peers::Peers::new(None),
            uploads: ImageUploads::new(),
            upload_origin: None,
        }
    }

    /// Publish the loopback origin the image `PUT` is served on. The listener
    /// must use [`LocalBackend::uploads`].
    pub fn with_upload_origin(mut self, origin: impl Into<String>) -> Self {
        self.upload_origin = Some(origin.into());
        self
    }

    /// Share a bounded upload registry across hosted tool calls. The host
    /// serves the byte route and installs an origin; its embedded Store still
    /// owns document writes.
    pub fn with_uploads(mut self, uploads: ImageUploads) -> Self {
        self.uploads = uploads;
        self
    }

    pub fn uploads(&self) -> ImageUploads {
        self.uploads.clone()
    }

    /// Write on peers saved under the Store root `root`, for a host whose
    /// root is not discovered (a test's embedded Store).
    #[cfg(test)]
    fn with_peer_pool(mut self, root: PathBuf) -> Self {
        self.peers = peers::Peers::new(Some(root));
        self
    }

    /// Answer the folder tools from `port` rather than over a dialled
    /// connection: for a host that holds the folders on disk itself.
    pub fn with_external_folders(mut self, port: Arc<dyn ExternalFolders>) -> Self {
        self.folder_port = Some(port);
        self
    }

    /// Use the same semantic backend over an in-process bounded Store worker.
    pub fn with_embedded(store: Arc<dyn EmbeddedStore>) -> Self {
        Self {
            segment: String::new(),
            root: None,
            client: Arc::new(Mutex::new(None)),
            folders: Arc::new(Mutex::new(None)),
            folder_port: None,
            dialer: None,
            embedded: Some(store),
            peers: peers::Peers::new(None),
            uploads: ImageUploads::new(),
            upload_origin: None,
        }
    }

    /// Find a store, starting one where that is this build's business.
    ///
    /// With an explicit `--root` it is a developer's or a test's store and this
    /// process must not guess how it should have been started; without one it
    /// is the ordinary desktop case, and `ensure_running` is what every other
    /// Koru client does — including its refusal to start a channel this binary
    /// does not serve ([ADR-112](../../../docs/decisions/ADR-101-125.md#adr-112-sixbinaries--a-release-is-six-binaries-and-the-launcher-starts-none-of-them)).
    fn dial(&self) -> Result<Client, ToolError> {
        if let Some(dialer) = &self.dialer {
            return dialer().map_err(ToolError::from);
        }
        match self.root.as_deref() {
            Some(root) => Ok(Client::open_at(&self.segment, root)?),
            None => Ok(Client::ensure(&self.segment)?),
        }
    }

    fn held(&self) -> std::sync::MutexGuard<'_, Option<Client>> {
        // Poisoning is not a reason to stop: what this guards is a handle, and
        // a panic cannot have left one half-written.
        self.client.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The current client, dialling one if there is none.
    fn connected(&self) -> Result<Client, ToolError> {
        let mut held = self.held();
        if let Some(client) = held.as_ref() {
            return Ok(client.clone());
        }
        let client = self.dial()?;
        *held = Some(client.clone());
        Ok(client)
    }

    /// Run a management call, re-dialling **once** if the store it was made
    /// against has gone.
    ///
    /// The lock is never held across the call itself: it guards the handle, not
    /// the request. `store_unreachable` means the request went nowhere and
    /// `unauthenticated` means the credential belonged to a store that is no
    /// longer there; neither is fixed by sending the same thing again to the
    /// same address, and both are fixed by finding out where the store is now.
    ///
    /// **A retried mutation may duplicate rather than fail.** `seed_document`
    /// carries an idempotency key and replays by construction; a repeated
    /// `capture_history` can leave a second history marker, and extraction's
    /// bare `create_document` a second empty document, in the narrow window
    /// where a request was applied and its answer lost. That is the trade this
    /// tree makes everywhere — duplication is recoverable, lost content is not
    /// — and the alternative is failing a call whose store is simply the next
    /// process along.
    fn store<T>(
        &self,
        call: impl Fn(&Client) -> Result<T, koru_store_core::errors::Error>,
    ) -> Result<T, ToolError> {
        let client = self.connected()?;
        match call(&client) {
            Err(error) if spent(&error) => {
                tracing::info!(code = %error.code(), "the store went away; dialling again");
                self.held().take();
                let fresh = self.connected()?;
                call(&fresh).map_err(ToolError::from)
            }
            other => other.map_err(ToolError::from),
        }
    }

    /// Run a read-only AI-facet call over the same reconnecting gateway client.
    fn ai<T>(
        &self,
        call: impl Fn(&Client) -> koru_api_client::AiResult<T>,
    ) -> Result<T, ToolError> {
        if self.embedded.is_some() {
            return Err(ToolError {
                code: "chat_tools_unavailable".into(),
                message: "This embedded Koru host does not provide chat tools.".into(),
                details: None,
            });
        }
        let client = self.connected()?;
        match call(&client) {
            Err(error) if spent_ai(&error) => {
                tracing::info!(code = %error.code, "the gateway went away; dialling again");
                self.held().take();
                let fresh = self.connected()?;
                call(&fresh).map_err(ai_tool_error)
            }
            other => other.map_err(ai_tool_error),
        }
    }

    fn workspaces(&self) -> Result<Vec<Workspace>, ToolError> {
        match &self.embedded {
            Some(store) => store.workspaces(),
            None => self.store(|client| client.workspaces()),
        }
    }

    fn documents(&self, workspace: StoreWorkspaceId) -> Result<Vec<DocumentEntry>, ToolError> {
        match &self.embedded {
            Some(store) => store.documents(workspace),
            None => self.store(|client| client.documents(workspace)),
        }
    }

    fn is_trashed(
        &self,
        workspace: StoreWorkspaceId,
        document: StoreDocumentId,
    ) -> Result<bool, ToolError> {
        match &self.embedded {
            Some(store) => store.is_trashed(workspace, document),
            None => Ok(false),
        }
    }

    fn search(
        &self,
        request: SearchRequest,
    ) -> Result<koru_store_wire::search::SearchResponse, ToolError> {
        match &self.embedded {
            Some(store) => store.search(request),
            None => self.store(|client| client.store().search(&request)),
        }
    }

    /// What is outstanding, from the store's read model.
    ///
    /// **One query, two transports.** The bridge asks the Store's HTTP route;
    /// an embedded host asks its port, which answers from the same task port
    /// the route reads (`koru_store_api::routes::tasks::answer`) — so Koru AI
    /// and a hosted replica list exactly the page the desktop does, rather
    /// than a second interpretation of a task.
    fn query_tasks(&self, query: &TaskQuery) -> Result<TaskQueryResponse, ToolError> {
        if let Some(store) = &self.embedded {
            return store.query_tasks(query.clone());
        }
        self.store(|client| client.store().query_tasks(query))
    }

    fn snapshot(
        &self,
        workspace: StoreWorkspaceId,
        document: StoreDocumentId,
    ) -> Result<Vec<u8>, ToolError> {
        match &self.embedded {
            Some(store) => store.snapshot(workspace, document),
            None => self.store(|client| client.snapshot(workspace, document)),
        }
    }

    fn create_empty_document(
        &self,
        workspace: StoreWorkspaceId,
        title: &str,
        kind: &str,
        attribution: Option<&str>,
    ) -> Result<StoreDocumentId, ToolError> {
        match (&self.embedded, attribution) {
            (Some(store), _) => {
                store.create_document(workspace, title.to_owned(), kind.to_owned(), attribution)
            }
            (None, None) => self.store(|client| client.create_document(workspace, title, kind)),
            // The desktop bridge serves one local person, whose commits carry
            // no message; a connection's call reaching it is a host composed
            // wrongly, and writing its manifest entry unattributed would be
            // the one failure nobody sees.
            (None, Some(_)) => Err(unattributable()),
        }
    }

    fn manifest_id(&self, workspace: StoreWorkspaceId) -> Result<StoreDocumentId, ToolError> {
        match &self.embedded {
            Some(store) => store.manifest_id(workspace),
            None => self.store(|client| client.manifest(workspace)),
        }
    }

    /// The one note a file carries, creating it when it has none.
    ///
    /// Idempotent in both modes: the store operation the embedded port wraps is
    /// idempotent by construction and reports `created` itself, and the HTTP
    /// route's `created` flag is the same fact passed through.
    fn ensure_file_note(
        &self,
        workspace: StoreWorkspaceId,
        file: StoreDocumentId,
    ) -> Result<(StoreDocumentId, bool), ToolError> {
        match &self.embedded {
            Some(store) => store.ensure_file_note(workspace, file),
            None => self.store(|client| {
                client
                    .ensure_file_note(workspace, file)
                    .map(|ensured| (ensured.id, ensured.created))
            }),
        }
    }

    fn seed_document(
        &self,
        request: EmbeddedSeedDocument,
    ) -> Result<EmbeddedSeededDocument, ToolError> {
        match &self.embedded {
            Some(store) => store.seed_document(request),
            None if request.attribution.is_some() => Err(unattributable()),
            None => self
                .store(|client| {
                    client.seed_document(
                        request.workspace,
                        &request.title,
                        &request.kind,
                        request.parent,
                        request.index,
                        &request.idempotency_key,
                        &request.request_hash,
                        request.initial_update.clone(),
                    )
                })
                .map(|seeded| EmbeddedSeededDocument {
                    id: seeded.id,
                    initial_update: seeded.initial_update,
                    replayed: seeded.replayed,
                }),
        }
    }

    fn capture_history(
        &self,
        workspace: StoreWorkspaceId,
        document: StoreDocumentId,
        request: CaptureHistory,
    ) -> Result<HistoryEntry, ToolError> {
        match &self.embedded {
            Some(store) => store.capture_history(workspace, document, request),
            None => self.store(|client| client.capture_history(workspace, document, &request)),
        }
    }

    fn history(
        &self,
        workspace: StoreWorkspaceId,
        document: StoreDocumentId,
        query: HistoryQuery,
    ) -> Result<HistoryPage, ToolError> {
        match &self.embedded {
            Some(store) => store.history(workspace, document, query),
            None => self.store(|client| client.history(workspace, document, &query)),
        }
    }

    fn history_snapshot(
        &self,
        workspace: StoreWorkspaceId,
        entry: HistoryEntryId,
    ) -> Result<Vec<u8>, ToolError> {
        match &self.embedded {
            Some(store) => store.history_snapshot(workspace, entry),
            None => self.store(|client| client.history_snapshot(workspace, entry)),
        }
    }

    fn blobs(&self, workspace: StoreWorkspaceId) -> Result<Vec<Blob>, ToolError> {
        match &self.embedded {
            Some(store) => store.blobs(workspace),
            None => self.store(|client| client.blobs(workspace)),
        }
    }

    fn get_blob(
        &self,
        workspace: StoreWorkspaceId,
        hash: &koru_store_core::model::BlobHash,
    ) -> Result<Vec<u8>, ToolError> {
        match &self.embedded {
            Some(store) => store.get_blob(workspace, hash.clone()),
            None => self.store(|client| client.get_blob(workspace, hash)),
        }
    }

    fn put_blob(
        &self,
        workspace: StoreWorkspaceId,
        bytes: Vec<u8>,
        mime: &str,
        filename: Option<&str>,
    ) -> Result<Blob, ToolError> {
        match &self.embedded {
            Some(store) => store.put_blob(workspace, bytes, mime, filename),
            None => self.store(|client| client.put_blob(workspace, bytes.clone(), mime, filename)),
        }
    }

    fn status(&self) -> Result<Status, ToolError> {
        match &self.embedded {
            Some(store) => store.status(),
            None => self.store(|client| client.status()),
        }
    }

    fn join(
        &self,
        workspace: StoreWorkspaceId,
        document: StoreDocumentId,
    ) -> Result<(DocumentSession, WorkspaceDoc), ToolError> {
        let (mut session, snapshot) = self.join_raw(workspace, document)?;
        let doc = WorkspaceDoc::from_snapshot(&snapshot)?;
        session.record_base(&doc);
        Ok((session, doc))
    }

    /// Join a document this call is about to **write**, and record the
    /// workspace it lives in if nothing ever did.
    ///
    /// **The bridge's own half of the store-path gap.**
    /// `WorkspaceDoc::create` is the only writer of the `C_META` workspace id
    /// and nothing on the store path calls it — the store hands out an empty
    /// `LoroDoc` that whoever opens it seeds nodes into. `koru-workspace`
    /// stamps at its two open seams, but a window is not involved here: this
    /// process reaches documents no window has ever had. Step 0 of every
    /// canonical task command's preflight is that read, so a `koru.due`
    /// through `edit_document` refused with
    /// `Malformed("the document carries no workspace id")` on exactly the
    /// documents an agent is most likely to meet — including the ones
    /// [`extract_to_document`](Self::extract_to_document) creates, which are
    /// made through the store and filled through this seam.
    ///
    /// `workspace` is the id the *request* addressed and the store confirmed;
    /// nothing here derives or invents one, per DATAMODEL §Identity. The stamp
    /// is idempotent, so a document that already carries an id keeps it.
    ///
    /// **Why the write paths and not [`join`](Self::join).** A stamp is a CRDT
    /// op, so it advances the document's version — and `read_document`
    /// publishes that version as `revision` without persisting a thing. Stamping
    /// on the read path would hand a caller a revision minted by a local peer
    /// nobody keeps, and the `edit_document` it then sent would be refused as
    /// `revision_conflict` against a document that had never heard of it. On a
    /// write path there is no such problem: `validate_base` asks whether the
    /// caller's base is *included*, and a stamp only ever adds.
    ///
    /// **The stamps ride in the document's next real commit** (TECHNICAL §5.5,
    /// Cloud MCP Plan 2.1). They are applied here in memory only and reach the
    /// Store with the edit that follows — never as a write of their own — so
    /// a call refused after this, by its base revision, a precondition or the
    /// validation fork, leaves the document exactly as it was, stamp included.
    /// They used to be committed here first, which made a refused edit a
    /// write.
    ///
    /// **History still works, through [`Editing::stored`].** Every write path
    /// captures a `*_before` entry, and [`capture`](Self::capture) hands the
    /// Store a frontier to fork at; a frontier naming the unpersisted stamp
    /// would be `version_unavailable`. So the frontier the Store holds is read
    /// here, *before* any stamp, and every `*_before` capture forks there: the
    /// before-entry is the document as the Store held it, which is exactly what
    /// it was. The `*_after` capture follows the persist, which carries the
    /// stamps, so it names a frontier the Store has.
    ///
    /// **And every commit it makes is attributed** when the call is an app
    /// connection's: [`Editing`] holds the subscription that labels each
    /// commit on this document with the call's `actor/1` message, from the
    /// stamps through the persist.
    ///
    /// Undo does not come into it — the bridge never calls `enable_undo`, so
    /// there is no history for the stamp to become the first step of. That is
    /// the one thing the desktop seam has to order around and this one does not.
    fn join_for_edit(
        &self,
        call: &Call,
        workspace: StoreWorkspaceId,
        document: StoreDocumentId,
    ) -> Result<(Editing, WorkspaceDoc), ToolError> {
        let (session, mut doc) = self.join(workspace, document)?;
        // Before the first op, the stamps included.
        let peer = self.peers.take();
        peer.pin(doc.doc());
        let stored = doc.doc().oplog_frontiers();
        let attributed = call.label(doc.doc());
        stamp_ids(&mut doc, workspace, document)?;
        Ok((
            Editing {
                session,
                stored,
                _attributed: attributed,
                _peer: peer,
            },
            doc,
        ))
    }

    /// Join a room and hand back its snapshot bytes undecoded.
    ///
    /// Two kinds of document arrive on this route now — a page, and the hidden
    /// `koru-system` document behind [`Self::system_document`] — and only the
    /// caller knows which type to open them as. The transport choice (an
    /// injected factory for a hermetic host, discovery otherwise) is the part
    /// they share, and it stays in one place.
    fn join_raw(
        &self,
        workspace: StoreWorkspaceId,
        document: StoreDocumentId,
    ) -> Result<(DocumentSession, Vec<u8>), ToolError> {
        // The embedded store answers without a socket, and has no room to
        // join. It cannot record the base version here — these bytes are
        // deliberately not decoded — so the caller does it after decoding,
        // and `persist` refuses rather than guesses if nobody did.
        if let Some(embedded) = &self.embedded {
            let snapshot = embedded.snapshot(workspace, document)?;
            return Ok((
                DocumentSession::Embedded {
                    workspace,
                    document,
                    before: None,
                },
                snapshot,
            ));
        }
        match &self.dialer {
            Some(dialer) => {
                let (session, snapshot) =
                    StoreSession::join_with_client_factory(dialer.clone(), workspace, document)?;
                Ok((DocumentSession::Remote(session), snapshot))
            }
            None => {
                let (session, snapshot) =
                    StoreSession::join(&self.segment, self.root.as_deref(), workspace, document)?;
                Ok((DocumentSession::Remote(session), snapshot))
            }
        }
    }

    /// The workspace's system document — the tag table and the custom
    /// attribute definitions — opened through the store as a client.
    ///
    /// **This is the third implementation of "find and open it" in the tree**,
    /// and the two that exist cannot be reached from here: `koru-workspace`'s
    /// is a private method on a `Workspace` this process has none of, and the
    /// daemon's `open_system_document` locks an in-process `AppState`. What
    /// stays shared is the *rule*, not a copy of it —
    /// [`SystemDoc::canonical_document`] picks the survivor and
    /// [`SystemDoc::absorb`] unions the rest, exactly as they do.
    ///
    /// It differs from the app's in one deliberate way: a duplicate is
    /// unioned and **left in the manifest**. Dropping it is a manifest write,
    /// and the manifest is the app's to keep tidy; a bridge that pruned rows
    /// as a side effect of tagging a task would be doing something nobody
    /// asked it to.
    ///
    /// **Through the port this backend has**, embedded or remote: listing and
    /// registering went straight to a desktop Store client, so an embedded
    /// host — Koru AI, a hosted replica — could not tag anything.
    ///
    /// `message`, when the call is an app connection's, labels every commit
    /// made on the system document from the moment it is opened — opening
    /// folds duplicate tags, which commits — and the registration of a new
    /// one.
    fn system_document(
        &self,
        workspace: StoreWorkspaceId,
        create: bool,
        message: Option<&str>,
    ) -> Result<Option<SystemSession>, ToolError> {
        let mut ids: Vec<CoreDocumentId> = self
            .documents(workspace)?
            .into_iter()
            .filter(|entry| entry.kind == koru_core::explore::KIND_SYSTEM)
            .map(|entry| koru_workspace::explore::koru_document(entry.id))
            .collect();
        ids.sort();
        ids.dedup();
        let loro = loro::LoroDoc::new();
        // On the saved peer only when there is one system document: folding a
        // duplicate imports another document's history, which may hold this
        // same peer's operations under the same counters.
        let peer = self.peers.take();
        if ids.len() <= 1 {
            peer.pin(&loro);
        }
        let attributed = message.map(|message| attribution::attribute_commits(&loro, message));

        let Some(canonical) = SystemDoc::canonical_document(&ids) else {
            if !create {
                return Ok(None);
            }
            // Registered with an empty title, the way the app registers it:
            // `explore::listed` filters the kind out of every listing, so a
            // name here would be a name nobody ever sees.
            let id = self.create_empty_document(
                workspace,
                "",
                koru_core::explore::KIND_SYSTEM,
                message,
            )?;
            let (mut session, snapshot) = self.join_raw(workspace, id)?;
            // Based on the *empty* version, so an embedded session exports the
            // whole of what it then writes — the seed `create` commits
            // included, which a base recorded after it would leave behind.
            session.record_version(loro::VersionVector::default());
            let mut doc = SystemDoc::create_on(loro)?;
            // The union is the seed plus whatever a racing peer already wrote.
            // Not persisted here: the batch that needed the table writes the
            // seed with its tags, one submission of the unit.
            doc.absorb(&snapshot)?;
            return Ok(Some(SystemSession {
                id,
                session: SessionGuard(session),
                doc,
                _attributed: attributed,
                _peer: peer,
            }));
        };

        let canonical = koru_workspace::explore::store_document(canonical);
        let (mut session, snapshot) = self.join_raw(workspace, canonical)?;
        // Based on the version the Store holds, read from the snapshot's
        // header before opening folds anything. A base taken after the fold
        // would leave the fold out of the update while the tags written on
        // top of it depend on it — and a delta whose causal ancestors are
        // missing imports `Ok` and applies nothing (STORE.md).
        let stored = loro::LoroDoc::decode_import_blob_meta(&snapshot, false).map_err(|error| {
            ToolError::invalid(format!("the system document did not open: {error}"))
        })?;
        session.record_version(stored.partial_end_vv);
        let mut doc = SystemDoc::from_snapshot_on(loro, &snapshot)?;
        for duplicate in ids
            .into_iter()
            .map(koru_workspace::explore::store_document)
            .filter(|id| *id != canonical)
        {
            if let Ok((extra, bytes)) = self.join_raw(workspace, duplicate) {
                if let Err(error) = doc.absorb(&bytes) {
                    tracing::debug!(%duplicate, "a duplicate system document did not absorb: {error}");
                }
                extra.leave();
            }
        }
        Ok(Some(SystemSession {
            id: canonical,
            session: SessionGuard(session),
            doc,
            _attributed: attributed,
            _peer: peer,
        }))
    }

    fn persist<T: Synced + ?Sized>(
        &self,
        session: &mut DocumentSession,
        doc: &mut T,
    ) -> Result<(), ToolError> {
        let peer = doc.peer_id();
        self.peers
            .persisting(peer, || self.persist_on_peer(session, doc))
    }

    fn persist_on_peer<T: Synced + ?Sized>(
        &self,
        session: &mut DocumentSession,
        doc: &mut T,
    ) -> Result<(), ToolError> {
        match session {
            DocumentSession::Remote(session) => {
                let Some(batch) = session.publish(doc)? else {
                    return Ok(());
                };
                let deadline = Instant::now() + Duration::from_secs(10);
                while !session.is_durable(batch) {
                    session.drain(doc)?;
                    if Instant::now() >= deadline {
                        return Err(ToolError {
                            code: "durability_timeout".into(),
                            message: "the Store did not acknowledge the edit within ten seconds"
                                .into(),
                            details: None,
                        });
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                Ok(())
            }
            DocumentSession::Embedded {
                workspace,
                document,
                before,
            } => {
                // **Refuse rather than guess.** `join_raw` cannot record the
                // base version — it hands back bytes it has not decoded — so
                // the caller does, right after decoding. Defaulting to "export
                // everything" here would look like it worked and would be the
                // one failure nobody notices.
                let Some(before) = before.as_ref() else {
                    return Err(ToolError {
                        code: "session_not_based".into(),
                        message: "an embedded session was not given its base version before saving"
                            .into(),
                        details: None,
                    });
                };
                let update = doc
                    .export_updates_since(before)
                    .map_err(ToolError::invalid)?;
                if update.is_empty() {
                    return Ok(());
                }
                self.embedded
                    .as_ref()
                    .expect("embedded document session has an embedded Store")
                    .persist_update(*workspace, *document, update)
            }
        }
    }

    fn file_json(
        &self,
        workspace: StoreWorkspaceId,
        entry: DocumentEntry,
    ) -> Result<Value, ToolError> {
        let snapshot = self.snapshot(workspace, entry.id)?;
        let doc = WorkspaceDoc::from_snapshot(&snapshot)?;
        let root = doc
            .children(Parent::Root)?
            .into_iter()
            .find(|id| doc.kind_of(*id) == Some(Kind::File))
            .ok_or_else(|| ToolError::invalid("file entry has no file root node"))?;
        let node = doc.read(root)?;
        let Content::Blob { hash, mime, .. } = node.content else {
            return Err(ToolError::invalid("file root has no blob content"));
        };
        let size = self
            .blobs(workspace)?
            .into_iter()
            .find(|blob| blob.hash.as_str() == hash.0)
            .map(|blob| blob.size);
        let mut file = json!({
            "file_id": entry.id.to_storage(),
            "name": entry.title,
            "mime": mime,
            "size": size,
            "hash": hash.0,
            "root_node_id": root.to_storage(),
            // The file's one note as a document id, so `list_files`,
            // `search_files` and `get_file` reveal the link; null when none.
            "note_id": entry.note.map(|note| note.to_storage()),
        });
        // Where it is kept, as a document says it: the Koru folder it is in,
        // named by `list_documents`' `folders`; absent at the top.
        if let Some(parent) = entry.parent {
            file["parent"] = json!(parent.to_storage());
        }
        Ok(file)
    }

    /// Mark the document's history at `at`, a frontier the Store holds: the
    /// [`Editing::stored`] frontier for a `*_before` entry, the persisted
    /// document's for an `*_after` one.
    fn capture(
        &self,
        workspace: StoreWorkspaceId,
        document: StoreDocumentId,
        at: &loro::Frontiers,
        reason: &str,
        boundary: Option<&str>,
    ) -> Result<Value, ToolError> {
        let request = CaptureHistory {
            reason: reason.into(),
            frontiers: Some(at.encode()),
            label: None,
            message: None,
            boundary: boundary.map(str::to_owned),
        };
        let entry = self.capture_history(workspace, document, request)?;
        serde_json::to_value(entry).map_err(|e| ToolError::invalid(e.to_string()))
    }

    /// Refuse a document the read tools would not open, in `read_document`'s
    /// own words, naming the field that carried it.
    ///
    /// **Every write and history tool asks this before it joins, stamps,
    /// captures or creates anything.** They used to join by id with no kind
    /// check at all, so a client could write into a run, a schedule or the
    /// system document — kinds it can neither list, search nor read here.
    /// Asked first, a refusal leaves nothing behind — and it is the first of
    /// the checks every mutation runs before its first write (TECHNICAL
    /// §5.5).
    fn ensure_readable(
        &self,
        workspace: StoreWorkspaceId,
        document: StoreDocumentId,
        field: &str,
    ) -> Result<(), ToolError> {
        self.ensure_document_kind(workspace, document, field, false)
    }

    /// Like [`Self::ensure_readable`], also admitting the hidden workspace
    /// `task-list` document (`KIND_TASK_LIST`) so `update_task` and
    /// `delete_task` can act on standalone tasks without opening that document
    /// to `read_document` or `edit_document`.
    fn ensure_task_host(
        &self,
        workspace: StoreWorkspaceId,
        document: StoreDocumentId,
        field: &str,
    ) -> Result<(), ToolError> {
        self.ensure_document_kind(workspace, document, field, true)
    }

    fn ensure_document_kind(
        &self,
        workspace: StoreWorkspaceId,
        document: StoreDocumentId,
        field: &str,
        allow_task_list: bool,
    ) -> Result<(), ToolError> {
        let entries = self.documents(workspace)?;
        if let Some(entry) = entries.iter().find(|entry| entry.id == document) {
            if is_entry_trashed(entry, &entries) {
                return Err(ToolError::in_trash(format!("{field} is in the Trash")));
            }
            if readable_kind(&entry.kind)
                || (allow_task_list && entry.kind == koru_core::explore::KIND_TASK_LIST)
            {
                return Ok(());
            }
            return Err(ToolError::invalid(format!(
                "{field} is not a page or a note in this workspace; use get_file for files"
            )));
        }
        if self.is_trashed(workspace, document)? {
            return Err(ToolError::in_trash(format!("{field} is in the Trash")));
        }
        Err(ToolError::not_found(format!(
            "{field} was not found in this workspace"
        )))
    }

    fn ensure_file(
        &self,
        workspace: StoreWorkspaceId,
        file: StoreDocumentId,
    ) -> Result<DocumentEntry, ToolError> {
        let entries = self.documents(workspace)?;
        if let Some(entry) = entries.iter().find(|entry| entry.id == file) {
            if is_entry_trashed(entry, &entries) {
                return Err(ToolError::in_trash("file_id is in the Trash"));
            }
            if entry.kind == koru_core::explore::KIND_FILE {
                return Ok(entry.clone());
            }
            return Err(ToolError::invalid(
                "file_id is not a file in this workspace",
            ));
        }
        if self.is_trashed(workspace, file)? {
            return Err(ToolError::in_trash("file_id is in the Trash"));
        }
        Err(ToolError::not_found(
            "file_id was not found in this workspace",
        ))
    }

    fn inline_context(&self, workspace: StoreWorkspaceId) -> Result<InlineContext, ToolError> {
        let profile = self
            .workspaces()?
            .into_iter()
            .find(|candidate| candidate.id == workspace)
            .map(|workspace| CoreProfileId::from_uuid(workspace.owner.as_uuid()))
            .ok_or_else(|| ToolError::invalid("workspace_id is not available"))?;
        let entries = self.documents(workspace)?;
        let documents = entries
            .iter()
            .filter(|entry| entry.kind == koru_core::explore::KIND_DOCUMENT)
            .map(|entry| (entry.id, entry.title.clone()))
            .collect();
        let files = entries
            .into_iter()
            .filter(|entry| entry.kind == koru_core::explore::KIND_FILE)
            .map(|entry| (entry.id, entry.title))
            .collect();
        Ok(InlineContext {
            profile,
            workspace: CoreWorkspaceId::from_uuid(workspace.as_uuid()),
            documents,
            files,
            attrs: AttrContext::default(),
        })
    }

    /// Answer this batch's tag names and custom keys out of the workspace
    /// system document — **on a fork, so nothing is created yet**.
    ///
    /// The answers are enough to validate a batch with: a tag that already
    /// exists resolves to the id it really has, and one that has to be created
    /// gets an id minted on the fork. What comes back beside the context is
    /// what the batch still *owes* the table, held until the batch is known
    /// good — [`PendingAttrs::commit`] is the only door to a real write and it
    /// opens after validation, so a rejected batch leaves the tag table
    /// exactly as it was (Q41, reversing ADR-190's fourth point).
    ///
    /// The fork is a snapshot round trip per edit that names a tag, and only
    /// then: a batch that asks the table nothing never opens a system document
    /// at all, and one whose names all exist settles without a fork surviving
    /// this call.
    fn attr_context<'a>(
        &self,
        call: &Call,
        workspace: StoreWorkspaceId,
        operations: &'a [EditOperation],
    ) -> Result<(AttrContext, PendingAttrs<'a>), ToolError> {
        let asked = AttrRequests::read(operations)?;
        if asked.is_empty() {
            return Ok((AttrContext::default(), PendingAttrs::Settled));
        }
        let now = koru_workspace::open::now_ms();
        // Opened read-only, even for a batch that will need a system document:
        // registering one is a manifest write, and a batch that fails
        // validation must not leave that behind either. `commit` creates it.
        let message = call.message();
        let Some(mut system) = self.system_document(workspace, false, message.as_deref())? else {
            // No system document. Every custom key is therefore undefined and
            // every named tag names nothing — which an empty table answers
            // exactly, refusal included. This one is a throwaway, so it *is*
            // the fork; the real table is registered by `commit`, if the batch
            // ever gets that far.
            let mut empty = SystemDoc::create()?;
            let (context, creates) = asked.resolve(&mut empty, now)?;
            let pending = match creates {
                true => PendingAttrs::Absent { workspace, asked },
                false => PendingAttrs::Settled,
            };
            return Ok((context, pending));
        };
        let (context, creates) = match asked.creates() {
            // A batch that only *reads* the table — a removal, a custom key —
            // cannot write, so the real document answers it and no snapshot is
            // taken. `remove_tag_by_an_unknown_name_creates_nothing` is what
            // holds that claim up.
            false => asked.resolve(&mut system.doc, now)?,
            true => asked.resolve_on_fork(&system.doc, now)?,
        };
        if !creates {
            // Every answer came off a record that already exists, so it is the
            // real table's answer too and there is nothing left to write.
            return Ok((context, PendingAttrs::Settled));
        }
        Ok((context, PendingAttrs::Held { system, asked }))
    }

    fn edit_document(&self, call: &Call, a: EditDocumentRequest) -> Result<Value, ToolError> {
        self.edit(call, a).map(|(answer, _)| answer)
    }

    /// `edit_document`, handing back the document as the edit left it, for a
    /// caller that answers with something read from it.
    ///
    /// **Every check, then every write** (TECHNICAL §5.5): readability, the
    /// tag table on a fork, the base revision and the whole batch on a
    /// validation fork all run before anything is written, the id stamps
    /// included. Then two effects in order — `system`, when the batch creates
    /// tags, and `document` — and a refusal of the second after the first
    /// landed answers `partially_saved` rather than pretending nothing did.
    fn edit(
        &self,
        call: &Call,
        a: EditDocumentRequest,
    ) -> Result<(Value, WorkspaceDoc), ToolError> {
        self.edit_in(call, a, false)
    }

    fn edit_in(
        &self,
        call: &Call,
        mut a: EditDocumentRequest,
        allow_task_list: bool,
    ) -> Result<(Value, WorkspaceDoc), ToolError> {
        // Ids left out and local names become UUIDs before anything else
        // reads the batch, so everything below sees only UUIDs.
        let created = local_ids::resolve_edit(&mut a.operations)?;
        let ws = workspace(&a.workspace_id)?;
        let doc_id = document(&a.document_id)?;
        self.ensure_document_kind(ws, doc_id, "document_id", allow_task_list)?;
        let mut inline_context = self.inline_context(ws)?;
        // Provisional answers, minted on a fork of the system
        // document: enough to validate with, and nothing written. Any
        // creation the batch implies is held in `pending`, which
        // writes nothing if this function leaves before committing it.
        let (provisional, mut pending) = self.attr_context(call, ws, &a.operations)?;
        inline_context.attrs = provisional;
        let (mut editing, mut doc) = self.join_for_edit(call, ws, doc_id)?;
        validate_base(&doc, &a.base_revision)?;
        let mut validation = doc.fork_for_read();
        apply_ops(&mut validation, &a.operations, &inline_context)?;

        let mut ledger = call.ledger();
        if pending.writes() {
            ledger.plan(
                EffectKind::System,
                pending.document().map(|id| id.to_storage()),
            );
        }
        ledger.plan(EffectKind::Document, Some(doc_id.to_storage()));
        let recovery = |_: &[effects::Effect]| {
            Recovery::sentence(
                "The tags were created; the edit was not saved. Retrying the edit is safe: existing tags are reused.",
            )
        };
        // Proved, so the tags this batch names may now exist. The real
        // pass runs on the ids that were persisted, never the fork's.
        let message = call.message();
        match pending.commit(self, message.as_deref()) {
            Ok((attrs, written)) => {
                if let Some(attrs) = attrs {
                    inline_context.attrs = attrs;
                }
                match written {
                    Some(system) => {
                        ledger.name(EffectKind::System, system.to_storage());
                        ledger.saved(EffectKind::System);
                    }
                    None => ledger.drop_plan(EffectKind::System),
                }
            }
            Err(error) => return Err(ledger.failed(&[EffectKind::System], error, recovery)),
        }
        let boundary = uuid::Uuid::new_v4().to_string();
        if call.device {
            self.capture(ws, doc_id, &editing.stored, "mcp_before", Some(&boundary))
                .map_err(|error| ledger.refused(error, recovery))?;
        }
        let tasks = apply_ops(&mut doc, &a.operations, &inline_context)
            .map_err(|error| ledger.refused(error, recovery))?;
        self.persist(&mut editing.session, &mut doc)
            .map_err(|error| ledger.failed(&[EffectKind::Document], error, recovery))?;
        let mut answer = json!({"revision": revision(&doc)});
        if call.device {
            // **After the durability wait**, best effort, one attempt. A
            // failed append keeps the task change and is never retried and
            // never fabricated later (SPEC §9), and the batch is the burst:
            // one delivery per `edit_document` call.
            tasks.deliver(&mut tasks::LogSink::default());
            let after = self.capture(
                ws,
                doc_id,
                &doc.doc().oplog_frontiers(),
                "mcp_after",
                Some(&boundary),
            )?;
            answer["history"] = after;
        }
        if !created.is_empty() {
            answer["created"] = Value::Object(created);
        }
        Ok((answer, doc))
    }

    /// List all live task lists in one workspace, in rail order.
    fn list_task_lists(&self, a: WorkspaceRequest) -> Result<Value, ToolError> {
        let ws = workspace(&a.workspace_id)?;
        let lists = match self.system_document(ws, false, None)? {
            None => Vec::new(),
            Some(system) => system
                .doc
                .list_tree()
                .nodes()
                .iter()
                .map(task_list_node_json)
                .collect(),
        };
        Ok(json!({
            "workspace_id": ws.to_storage(),
            "lists": lists,
        }))
    }

    /// Create a task list in the workspace's hidden system document.
    ///
    /// Reuses a live sibling with the same folded name without modifying it
    /// (`SystemDoc::create_list_under`), answering `created: false`.
    fn create_task_list(&self, call: &Call, a: CreateTaskListRequest) -> Result<Value, ToolError> {
        let ws = workspace(&a.workspace_id)?;
        let name = validate_task_list_name(&a.name)?;
        let color = task_accent_color("create_task_list", a.color.as_deref())?;
        let parent = a.parent_list_id.as_deref().map(parse_list_id).transpose()?;
        let message = call.message();
        let mut system = self
            .system_document(ws, true, message.as_deref())?
            .ok_or_else(|| {
                ToolError::invalid("the workspace system document could not be created")
            })?;
        if let Some(parent_id) = parent
            && system.doc.list_tree().node(parent_id).is_none()
        {
            return Err(ToolError::not_found(
                "parent_list_id was not found in this workspace",
            ));
        }
        let now = koru_workspace::open::now_ms();
        let (list_id, created) = match system.doc.create_list_under(parent, name, color, now)? {
            koru_core::system::ListCreation::Created(id) => (id, true),
            koru_core::system::ListCreation::Existing(id) => (id, false),
        };
        if created {
            self.persist(&mut system.session.0, &mut system.doc)?;
        }
        let tree = system.doc.list_tree();
        let node = tree
            .node(list_id)
            .ok_or_else(|| ToolError::invalid("the created task list was not found"))?;
        Ok(json!({
            "workspace_id": ws.to_storage(),
            "created": created,
            "list": task_list_node_json(node),
        }))
    }

    /// Rename a task list and/or set or clear its swatch color.
    fn update_task_list(&self, call: &Call, a: UpdateTaskListRequest) -> Result<Value, ToolError> {
        let ws = workspace(&a.workspace_id)?;
        let list_id = parse_list_id(&a.list_id)?;
        if a.name.is_none() && a.color.is_none() {
            return Err(ToolError::invalid(
                "update_task_list needs name or color; null clears color",
            ));
        }
        let name = a.name.as_deref().map(validate_task_list_name).transpose()?;
        let color = match a.color.as_ref() {
            None => None,
            Some(inner) => Some(task_accent_color("update_task_list", inner.as_deref())?),
        };
        let message = call.message();
        let Some(mut system) = self.system_document(ws, false, message.as_deref())? else {
            return Err(ToolError::not_found(
                "list_id was not found in this workspace",
            ));
        };
        if system.doc.list_entry(list_id).is_none() {
            return Err(ToolError::not_found(
                "list_id was not found in this workspace",
            ));
        }
        if let Some(name) = name {
            system.doc.rename_list(list_id, name)?;
        }
        if let Some(color) = color {
            system.doc.set_list_color(list_id, color)?;
        }
        self.persist(&mut system.session.0, &mut system.doc)?;
        let tree = system.doc.list_tree();
        let node = tree
            .node(list_id)
            .ok_or_else(|| ToolError::not_found("list_id was not found in this workspace"))?;
        Ok(json!({
            "workspace_id": ws.to_storage(),
            "list": task_list_node_json(node),
        }))
    }

    /// Create a standalone task directly in the workspace's hidden `task-list`
    /// document, without creating a user page.
    fn create_task(&self, call: &Call, a: CreateTaskRequest) -> Result<Value, ToolError> {
        let ws = workspace(&a.workspace_id)?;
        let title = a.title.trim();
        if title.is_empty() {
            return Err(ToolError::invalid("create_task title must not be empty"));
        }
        if title.chars().any(char::is_control) {
            return Err(ToolError::invalid(
                "create_task title must not contain control characters",
            ));
        }
        // Validate every attribute before touching the store so a bad call
        // never creates a `task-list` document or mutates anything.
        if let Some(due) = &a.due {
            let value = AttributeValue::from(due.clone()).to_core()?;
            due_value(koru_core::attributes::KEY_DUE, value)?;
        }
        let color = task_accent_color("create_task", a.color.as_deref())?;
        let list_id = a.list.as_deref().map(parse_list_id).transpose()?;
        if let Some(list_id) = list_id {
            let exists = self
                .system_document(ws, false, None)?
                .is_some_and(|system| system.doc.list_entry(list_id).is_some());
            if !exists {
                return Err(ToolError::not_found(
                    "list was not found in this workspace; list_task_lists or create_task_list first",
                ));
            }
        }
        let tags: Vec<String> = match a.tags {
            None => Vec::new(),
            Some(raw) => raw
                .into_iter()
                .map(|tag| {
                    let trimmed = tag.trim();
                    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
                        Err(ToolError::invalid(
                            "create_task tags must be non-empty strings without control characters",
                        ))
                    } else {
                        Ok(trimmed.to_owned())
                    }
                })
                .collect::<Result<Vec<_>, _>>()?,
        };

        let entries = self.documents(ws)?;
        let existing_ids: Vec<CoreDocumentId> = entries
            .iter()
            .filter(|entry| {
                entry.kind == koru_core::explore::KIND_TASK_LIST
                    && !is_entry_trashed(entry, &entries)
            })
            .map(|entry| koru_workspace::explore::koru_document(entry.id))
            .collect();
        let doc_id = match koru_workspace::tasks::pick_task_list(&existing_ids) {
            Some(id) => koru_workspace::explore::store_document(id),
            None => {
                let message = call.message();
                self.create_empty_document(
                    ws,
                    koru_workspace::tasks::TASK_LIST_TITLE,
                    koru_core::explore::KIND_TASK_LIST,
                    message.as_deref(),
                )?
            }
        };
        let (_, current_doc) = self.join(ws, doc_id)?;

        let task_node = NodeId::new();
        let node_id = task_node.to_storage();
        let expected = title.to_owned();
        let mut operations = vec![EditOperation::PlantTask {
            node_id: node_id.clone(),
            title: expected.clone(),
        }];
        if let Some(due) = a.due {
            operations.push(EditOperation::SetAttribute {
                node_id: node_id.clone(),
                expected: expected.clone(),
                key: koru_core::attributes::KEY_DUE.into(),
                value: AttributeValue::from(due),
            });
        }
        if let Some(priority) = a.priority {
            operations.push(EditOperation::SetAttribute {
                node_id: node_id.clone(),
                expected: expected.clone(),
                key: koru_core::attributes::KEY_PRIORITY.into(),
                value: AttributeValue::Text {
                    value: priority.token().into(),
                },
            });
        }
        if let Some(list_id) = list_id {
            operations.push(EditOperation::SetAttribute {
                node_id: node_id.clone(),
                expected: expected.clone(),
                key: koru_core::attributes::KEY_LIST.into(),
                value: AttributeValue::Text {
                    value: list_id.to_storage(),
                },
            });
        }
        if let Some(color) = color {
            operations.push(EditOperation::SetAttribute {
                node_id: node_id.clone(),
                expected: expected.clone(),
                key: koru_core::attributes::KEY_COLOR.into(),
                value: AttributeValue::Text {
                    value: color.into(),
                },
            });
        }
        for tag in tags {
            operations.push(EditOperation::AddTag {
                node_id: node_id.clone(),
                expected: expected.clone(),
                tag: Some(tag),
                tag_id: None,
            });
        }
        if a.today == Some(true) {
            operations.push(EditOperation::SetToday {
                node_id: node_id.clone(),
                today: true,
            });
        }
        if a.done == Some(true) {
            operations.push(EditOperation::SetDone {
                node_id: node_id.clone(),
                expected,
                done: true,
            });
        }

        let (mut answer, doc) = self.edit_in(
            call,
            EditDocumentRequest {
                workspace_id: a.workspace_id,
                document_id: doc_id.to_storage(),
                base_revision: revision(&current_doc),
                operations,
            },
            true,
        )?;
        answer["task"] = task_json(&doc, ws, doc_id, task_node)?;
        Ok(answer)
    }

    /// Change one task by the identity `list_tasks` answers, without a
    /// document read: so a bridge serving `tasks` alone can complete what it
    /// lists.
    ///
    /// **It is `edit_document`, not a second mutation path.** The changes
    /// become the operations an agent would have sent — `set_attribute` and
    /// `clear_attribute` of `koru.due`, `koru.priority`, `koru.list` and
    /// `koru.color`, optional `replace_text`, `today` pin, then `set_done` —
    /// and run through [`edit_in`](Self::edit_in): the same fork validation,
    /// task commands, history markers, durability wait and activity attempt.
    /// What this adds is the read the agent did not make — the revision, and
    /// the node's exact text for each `expected` — and the precondition that
    /// read is checked against: the `title` the row reported, computed by the
    /// read model's own rule (`koru_title::resolve_title`).
    fn update_task(&self, call: &Call, a: UpdateTaskRequest) -> Result<Value, ToolError> {
        let ws = workspace(&a.workspace_id)?;
        let doc_id = document(&a.document_id)?;
        let id = node(&a.node_id)?;
        if a.title.is_none()
            && a.done.is_none()
            && a.due.is_none()
            && a.priority.is_none()
            && a.list.is_none()
            && a.color.is_none()
            && a.today.is_none()
        {
            return Err(ToolError::invalid(
                "update_task needs title, done, due, priority, list, color or today; null clears due, priority, list or color",
            ));
        }
        let new_title = match a.title.as_deref() {
            None => None,
            Some(raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
                    return Err(ToolError::invalid(
                        "update_task title must be non-empty without control characters",
                    ));
                }
                Some(trimmed.to_owned())
            }
        };
        let color_change = match a.color.as_ref() {
            None => None,
            Some(inner) => Some(task_accent_color("update_task", inner.as_deref())?),
        };
        let list_change = match a.list.as_ref() {
            None => None,
            Some(None) => Some(None),
            Some(Some(raw)) => {
                let list_id = parse_list_id(raw)?;
                let exists = self
                    .system_document(ws, false, None)?
                    .is_some_and(|system| system.doc.list_entry(list_id).is_some());
                if !exists {
                    return Err(ToolError::not_found(
                        "list was not found in this workspace; list_task_lists or create_task_list first",
                    ));
                }
                Some(Some(list_id.to_storage()))
            }
        };
        self.ensure_task_host(ws, doc_id, "document_id")?;
        let (_, doc) = self.join(ws, doc_id)?;
        let retry = |code: &str, message: String| ToolError {
            code: code.into(),
            message,
            details: Some(json!({"node_id": id.to_storage(), "retry": "list_tasks"})),
        };
        let current = match doc.read(id) {
            Ok(current) => current,
            Err(koru_core::StoreError::NoSuchNode(_)) => {
                return Err(retry(
                    "stale_node",
                    format!(
                        "node {} is not in that document; list_tasks again for the task's current ids",
                        id.to_storage()
                    ),
                ));
            }
            Err(error) => return Err(error.into()),
        };
        if !koru_core::tasks::is_task(&koru_core::tasks::TaskFields::of(&current)) {
            return Err(retry(
                "invalid_request",
                format!(
                    "node {} is not a task; update_task changes what list_tasks lists",
                    id.to_storage()
                ),
            ));
        }
        // An image or a file has no text, so there is nothing to be stale
        // about and the node id is the target — `edit_document`'s own rule.
        let text = current.content.as_text().unwrap_or_default().to_owned();
        if current.content.as_text().is_some()
            && a.expected != text
            && a.expected != koru_title::resolve_title(&text, current.meta.name.as_deref())
        {
            return Err(retry(
                "precondition_failed",
                format!(
                    "update_task expected does not match task {}; list_tasks again and retry with its title",
                    id.to_storage()
                ),
            ));
        }

        let node_id = || a.node_id.clone();
        let expected = || text.clone();
        let set_or_clear = |key: &str, value: Option<AttributeValue>| match value {
            Some(value) => EditOperation::SetAttribute {
                node_id: node_id(),
                expected: expected(),
                key: key.into(),
                value,
            },
            None => EditOperation::ClearAttribute {
                node_id: node_id(),
                expected: expected(),
                key: key.into(),
            },
        };
        let mut operations = Vec::new();
        if let Some(due) = a.due {
            operations.push(set_or_clear(
                koru_core::attributes::KEY_DUE,
                due.map(AttributeValue::from),
            ));
        }
        if let Some(priority) = a.priority {
            operations.push(set_or_clear(
                koru_core::attributes::KEY_PRIORITY,
                priority.map(|priority| AttributeValue::Text {
                    value: priority.token().into(),
                }),
            ));
        }
        if let Some(list) = list_change {
            operations.push(set_or_clear(
                koru_core::attributes::KEY_LIST,
                list.map(|value| AttributeValue::Text { value }),
            ));
        }
        if let Some(color) = color_change {
            operations.push(set_or_clear(
                koru_core::attributes::KEY_COLOR,
                color.map(|value| AttributeValue::Text {
                    value: value.into(),
                }),
            ));
        }
        if let Some(today) = a.today {
            operations.push(EditOperation::SetToday {
                node_id: node_id(),
                today,
            });
        }
        // Rename after attributes (which still expect the original text) and
        // before `set_done` (which uses the updated text if renamed).
        let done_expected = if let Some(new_title) = new_title {
            operations.push(EditOperation::ReplaceText {
                node_id: node_id(),
                expected: expected(),
                text: new_title.clone(),
            });
            new_title
        } else {
            expected()
        };
        // Last: what the task carries first, then whether it is done.
        if let Some(done) = a.done {
            operations.push(EditOperation::SetDone {
                node_id: node_id(),
                expected: done_expected,
                done,
            });
        }
        let (mut answer, doc) = self.edit_in(
            call,
            EditDocumentRequest {
                workspace_id: a.workspace_id,
                document_id: a.document_id,
                base_revision: revision(&doc),
                operations,
            },
            true,
        )?;
        answer["task"] = task_json(&doc, ws, doc_id, id)?;
        Ok(answer)
    }

    /// Delete one task by a `list_tasks` row's identity, checking `expected`
    /// before removing the node through [`edit_in`](Self::edit_in).
    fn delete_task(&self, call: &Call, a: DeleteTaskRequest) -> Result<Value, ToolError> {
        let ws = workspace(&a.workspace_id)?;
        let doc_id = document(&a.document_id)?;
        let id = node(&a.node_id)?;
        self.ensure_task_host(ws, doc_id, "document_id")?;
        let (_, doc) = self.join(ws, doc_id)?;
        let retry = |code: &str, message: String| ToolError {
            code: code.into(),
            message,
            details: Some(json!({"node_id": id.to_storage(), "retry": "list_tasks"})),
        };
        let current = match doc.read(id) {
            Ok(current) => current,
            Err(koru_core::StoreError::NoSuchNode(_)) => {
                return Err(retry(
                    "stale_node",
                    format!(
                        "node {} is not in that document; list_tasks again for the task's current ids",
                        id.to_storage()
                    ),
                ));
            }
            Err(error) => return Err(error.into()),
        };
        if !koru_core::tasks::is_task(&koru_core::tasks::TaskFields::of(&current)) {
            return Err(retry(
                "invalid_request",
                format!(
                    "node {} is not a task; delete_task removes what list_tasks lists",
                    id.to_storage()
                ),
            ));
        }
        let text = current.content.as_text().unwrap_or_default().to_owned();
        if current.content.as_text().is_some()
            && a.expected != text
            && a.expected != koru_title::resolve_title(&text, current.meta.name.as_deref())
        {
            return Err(retry(
                "precondition_failed",
                format!(
                    "delete_task expected does not match task {}; list_tasks again and retry with its title",
                    id.to_storage()
                ),
            ));
        }
        let (mut answer, _) = self.edit_in(
            call,
            EditDocumentRequest {
                workspace_id: a.workspace_id,
                document_id: a.document_id,
                base_revision: revision(&doc),
                operations: vec![EditOperation::Remove {
                    node_id: a.node_id,
                    expected: text,
                }],
            },
            true,
        )?;
        answer["deleted"] = Value::Bool(true);
        answer["workspace_id"] = Value::String(ws.to_storage());
        answer["document_id"] = Value::String(doc_id.to_storage());
        answer["node_id"] = Value::String(id.to_storage());
        Ok(answer)
    }

    /// Mint a scoped upload. The bytes travel in a later `PUT`, not here.
    fn create_image_upload(
        &self,
        context: &RequestContext,
        a: CreateImageUploadRequest,
    ) -> Result<Value, ToolError> {
        let ws = workspace(&a.workspace_id)?;
        if self.upload_origin.is_none() {
            let Some(store) = &self.embedded else {
                return Err(image_upload::image_upload_unavailable());
            };
            let grant = store.create_image_upload(
                ws,
                &context.tenant,
                &context.principal,
                a.name.as_deref(),
            )?;
            let Some(origin) = grant
                .url_origin
                .clone()
                .or_else(|| self.upload_origin.clone())
            else {
                return Err(image_upload::image_upload_unavailable());
            };
            return Ok(image_upload::grant_json(&grant, &origin));
        }
        let Some(origin) = &self.upload_origin else {
            return Err(image_upload::image_upload_unavailable());
        };
        let grant = self.uploads.create(
            image_upload::UploadScope {
                workspace_id: a.workspace_id,
                tenant: context.tenant.clone(),
                principal: context.principal.clone(),
            },
            a.name,
            koru_store_core::model::Timestamp::now().millis(),
        )?;
        Ok(image_upload::grant_json(&grant, origin))
    }

    /// Place a verified upload as a new image, or replace one image's bytes.
    ///
    /// A lost response is a replay: the same node already showing this hash
    /// returns the current revision and does not insert another block. A stale
    /// revision is refused only when the document does not already show that
    /// image. Claims for a hosted caller were enforced before this runs.
    fn add_image(
        &self,
        call: &Call,
        context: &RequestContext,
        a: AddImageRequest,
    ) -> Result<Value, ToolError> {
        let image = self.verified_upload(context, &a.workspace_id, &a.upload_id)?;
        let (node_id, created) = local_ids::resolve_single(a.node_id)?;
        let ws = workspace(&a.workspace_id)?;
        let doc_id = document(&a.document_id)?;
        self.ensure_readable(ws, doc_id, "document_id")?;
        let (_, doc) = self.join(ws, doc_id)?;
        if image_upload::decide_insert(
            &doc,
            &a.base_revision,
            &node_id,
            &image,
            a.caption.as_deref(),
        )? == image_upload::PlaceDecision::Replay
        {
            let mut answer = image_upload::image_result(&doc, &node_id, &image, true);
            if !created.is_empty() {
                answer["created"] = Value::Object(created);
            }
            return Ok(answer);
        }
        let mut answer = self.edit_document(
            call,
            EditDocumentRequest {
                workspace_id: a.workspace_id,
                document_id: a.document_id,
                base_revision: a.base_revision,
                operations: vec![EditOperation::InsertImage {
                    node_id: node_id.clone(),
                    parent_id: a.parent_id,
                    after_node_id: a.after_node_id,
                    hash: image.hash.clone(),
                    mime: image.mime.clone(),
                    width: image.width,
                    height: image.height,
                    caption: a.caption.clone(),
                }],
            },
        )?;
        stamp_image_fields(&mut answer, &node_id, &image, a.caption.as_deref(), false);
        if let Some(object) = answer.as_object_mut()
            && !created.is_empty()
        {
            object.insert("created".into(), Value::Object(created));
        }
        Ok(answer)
    }

    fn replace_image(
        &self,
        call: &Call,
        context: &RequestContext,
        a: ReplaceImageRequest,
    ) -> Result<Value, ToolError> {
        let image = self.verified_upload(context, &a.workspace_id, &a.upload_id)?;
        let ws = workspace(&a.workspace_id)?;
        let doc_id = document(&a.document_id)?;
        self.ensure_readable(ws, doc_id, "document_id")?;
        let (_, doc) = self.join(ws, doc_id)?;
        if image_upload::decide_replace(
            &doc,
            &a.base_revision,
            &a.node_id,
            &image,
            a.caption.as_deref(),
        )? == image_upload::PlaceDecision::Replay
        {
            return Ok(image_upload::image_result(&doc, &a.node_id, &image, true));
        }
        let caption = a.caption.clone().or_else(|| {
            node(&a.node_id)
                .ok()
                .and_then(|id| doc.read(id).ok())
                .and_then(|node| node.meta.name)
        });
        let mut answer = self.edit_document(
            call,
            EditDocumentRequest {
                workspace_id: a.workspace_id,
                document_id: a.document_id,
                base_revision: a.base_revision,
                operations: vec![EditOperation::ReplaceImage {
                    node_id: a.node_id.clone(),
                    hash: image.hash.clone(),
                    mime: image.mime.clone(),
                    width: image.width,
                    height: image.height,
                    caption: a.caption.clone(),
                }],
            },
        )?;
        stamp_image_fields(&mut answer, &a.node_id, &image, caption.as_deref(), false);
        Ok(answer)
    }

    fn verified_upload(
        &self,
        context: &RequestContext,
        workspace_id: &str,
        upload_id: &str,
    ) -> Result<VerifiedImage, ToolError> {
        let ws = workspace(workspace_id)?;
        if self.upload_origin.is_none()
            && let Some(store) = &self.embedded
        {
            return store.verified_image_upload(ws, &context.tenant, &context.principal, upload_id);
        }
        self.uploads.verified(
            &image_upload::UploadScope {
                workspace_id: workspace_id.to_owned(),
                tenant: context.tenant.clone(),
                principal: context.principal.clone(),
            },
            upload_id,
            koru_store_core::model::Timestamp::now().millis(),
        )
    }

    /// Move blocks into another document, leaving a link pill behind.
    ///
    /// **Every check, then every write** (TECHNICAL §5.5): both ends are
    /// readable, the base revision holds, the first block still says
    /// `expected`, and the whole source-side replacement is proved on a fork —
    /// all before the first write, so a refused extraction leaves no stamp,
    /// no empty page and no history entry. Then the effects in the contract's
    /// order: for a new destination its empty page and manifest entry, then
    /// the destination with the moved content, then the source. The
    /// destination is always written before the source, so a refusal in
    /// between leaves the content in both documents rather than in neither,
    /// and is answered `partially_saved` with the recovery fields.
    fn extract_to_document(
        &self,
        call: &Call,
        a: ExtractToDocumentRequest,
    ) -> Result<Value, ToolError> {
        let workspace = workspace(&a.workspace_id)?;
        let source_document = document(&a.source_document_id)?;
        let context = self.inline_context(workspace)?;

        // Exactly one destination: a title to create, or a document to join.
        let (new_title, existing_target) = match (&a.new_document_title, &a.target_document_id) {
            (Some(title), None) => (Some(title.as_str()), None),
            (None, Some(target)) => (None, Some(document(target)?)),
            _ => {
                return Err(ToolError::invalid(
                    "pass exactly one of new_document_title and target_document_id",
                ));
            }
        };
        if existing_target == Some(source_document) {
            return Err(ToolError::invalid(
                "target_document_id must differ from source_document_id; \
                 use edit operations to move within one document",
            ));
        }
        // Both ends, before either is joined or a destination is created: a
        // refused move must leave no stamp and no empty page behind.
        self.ensure_readable(workspace, source_document, "source_document_id")?;
        if let Some(target) = existing_target {
            self.ensure_readable(workspace, target, "target_document_id")?;
        }
        let under = a
            .under_node_id
            .as_deref()
            .map(|raw| node(raw))
            .transpose()?;

        let mut source_nodes = vec![node(&a.source_node_id)?];
        for raw in &a.extra_source_node_ids {
            source_nodes.push(node(raw)?);
        }
        let (mut source_editing, mut source) =
            self.join_for_edit(call, workspace, source_document)?;
        validate_base(&source, &a.base_revision)?;

        for (i, &source_node) in source_nodes.iter().enumerate() {
            let value = source.read(source_node)?;
            if value.kind == Kind::Document || source.parent(source_node)? == Parent::Root {
                return Err(ToolError::invalid(
                    "every source node must name a document-body block, not a document root",
                ));
            }
            if i == 0 && value.content.as_text() != Some(a.expected.as_str()) {
                return Err(ToolError {
                    code: "precondition_failed".into(),
                    message: "extract_to_document expected value does not match".into(),
                    details: None,
                });
            }
        }
        let cuttings = source_nodes
            .iter()
            .map(|&source_node| source.cutting(source_node))
            .collect::<Result<Vec<_>, _>>()?;

        // Prove the complete source-side replacement before touching any
        // destination. Validation uses an otherwise meaningless route; only
        // shape, position and rollback behaviour matter on this fork.
        let mut validation = source.fork_for_read();
        let validation_attr = context.routed_document_attr(StoreDocumentId::new(), "validation");
        validation.replace_subtrees_with_pill(&source_nodes, &validation_attr)?;

        // The trail pill's caption: the created title, or what the workspace
        // calls the existing destination.
        let label = match (new_title, existing_target) {
            (Some(title), _) => title.to_owned(),
            (None, Some(target)) => context
                .documents
                .get(&target)
                .cloned()
                .unwrap_or_else(|| "Untitled".into()),
            (None, None) => unreachable!("one destination was proven above"),
        };

        // Every check has passed; from here on, each step is an effect.
        let mut ledger = call.ledger();
        let created = existing_target.is_none();
        if created {
            ledger.plan(EffectKind::DestinationSeed, None);
            ledger.plan(EffectKind::Manifest, None);
        }
        ledger.plan(
            EffectKind::Destination,
            existing_target.map(|target| target.to_storage()),
        );
        ledger.plan(EffectKind::Source, Some(source_document.to_storage()));
        let mut target_document = existing_target;
        let recovery = move |effects: &[effects::Effect]| {
            extraction_recovery(effects, target_document, source_document)
        };
        let message = call.message();
        if created {
            match self.create_empty_document(
                workspace,
                new_title.unwrap_or_default(),
                "page",
                message.as_deref(),
            ) {
                Ok(id) => {
                    target_document = Some(id);
                    for effect in [EffectKind::DestinationSeed, EffectKind::Destination] {
                        ledger.name(effect, id.to_storage());
                    }
                    ledger.saved(EffectKind::DestinationSeed);
                    ledger.saved(EffectKind::Manifest);
                }
                Err(error) => {
                    self.name_manifest(&mut ledger, workspace);
                    return Err(ledger.failed(
                        &[EffectKind::DestinationSeed, EffectKind::Manifest],
                        error,
                        recovery,
                    ));
                }
            }
        }
        let target_document = target_document.expect("a destination exists from here");
        let recovery = move |effects: &[effects::Effect]| {
            extraction_recovery(effects, Some(target_document), source_document)
        };
        // What stops the sequence before or at an effect, once the first one
        // landed: the manifest's id is asked for only then.
        let refused = |ledger: &mut Ledger, error: ToolError| {
            self.name_manifest(ledger, workspace);
            ledger.refused(error, recovery)
        };
        let failed = |ledger: &mut Ledger, effect: EffectKind, error: ToolError| {
            self.name_manifest(ledger, workspace);
            ledger.failed(&[effect], error, recovery)
        };

        let (mut target_editing, mut target) = self
            .join_for_edit(call, workspace, target_document)
            .map_err(|error| refused(&mut ledger, error))?;
        let target_boundary = uuid::Uuid::new_v4().to_string();
        if call.device {
            self.capture(
                workspace,
                target_document,
                &target_editing.stored,
                "mcp_before",
                Some(&target_boundary),
            )
            .map_err(|error| refused(&mut ledger, error))?;
        }
        // Where the content goes. A created document gets its root here; an
        // existing one already has one, and `under` — when it still resolves —
        // names a block to land first beneath instead of the top.
        let anchor = if created {
            target
                .insert(Parent::Root, Node::document(new_title.unwrap_or_default())?)
                .map_err(ToolError::from)
                .map_err(|error| refused(&mut ledger, error))?
        } else {
            let root = target
                .children(Parent::Root)
                .ok()
                .into_iter()
                .flatten()
                .find(|&id| target.kind_of(id) == Some(Kind::Document))
                .ok_or_else(|| {
                    refused(
                        &mut ledger,
                        ToolError::invalid("the destination document has no content root"),
                    )
                })?;
            under
                .filter(|&node| target.read(node).is_ok())
                .unwrap_or(root)
        };
        // Planting appends; an existing destination wants the moved content
        // first, in its original order.
        for (index, cutting) in cuttings.iter().enumerate() {
            let planted = target
                .plant(cutting, Parent::Node(anchor), "")
                .map_err(ToolError::from)
                .map_err(|error| refused(&mut ledger, error))?;
            if !created {
                target
                    .move_node(planted, Parent::Node(anchor), index)
                    .map_err(ToolError::from)
                    .map_err(|error| refused(&mut ledger, error))?;
            }
        }
        self.persist(&mut target_editing.session, &mut target)
            .map_err(|error| failed(&mut ledger, EffectKind::Destination, error))?;
        ledger.saved(EffectKind::Destination);
        let target_history = if call.device {
            Some(
                self.capture(
                    workspace,
                    target_document,
                    &target.doc().oplog_frontiers(),
                    "mcp_after",
                    Some(&target_boundary),
                )
                .map_err(|error| refused(&mut ledger, error))?,
            )
        } else {
            None
        };

        let source_boundary = uuid::Uuid::new_v4().to_string();
        if call.device {
            // At the frontier the Store holds the source at: its own stamp,
            // if it owed one, is still only in memory.
            self.capture(
                workspace,
                source_document,
                &source_editing.stored,
                "mcp_before",
                Some(&source_boundary),
            )
            .map_err(|error| refused(&mut ledger, error))?;
        }
        // Deep-link the pill to the heading the content went under, when one
        // was chosen; the anchor of a created document is its root, which the
        // document-level reference already means.
        let link_node = (!created)
            .then_some(under)
            .flatten()
            .filter(|&node| target.read(node).is_ok());
        let attr = context.document_reference_attr(target_document, link_node, &label);
        let replacement = source
            .replace_subtrees_with_pill(&source_nodes, &attr)
            .map_err(ToolError::from)
            .map_err(|error| refused(&mut ledger, error))?;
        self.persist(&mut source_editing.session, &mut source)
            .map_err(|error| failed(&mut ledger, EffectKind::Source, error))?;

        let mut answer = json!({
            "document_id": target_document.to_storage(),
            "document_revision": revision(&target),
            "source_revision": revision(&source),
            "source_link_node_id": replacement.to_storage(),
        });
        if let Some(target_history) = target_history {
            // Every effect is saved. A history marker that cannot be written
            // now is a local failure after the move, answered as it always
            // was: with the recovery fields, the source changed.
            let source_history = self
                .capture(
                    workspace,
                    source_document,
                    &source.doc().oplog_frontiers(),
                    "mcp_after",
                    Some(&source_boundary),
                )
                .map_err(|error| {
                    error.with_details(extraction_details(
                        created.then_some(target_document),
                        Some(target_document),
                        source_document,
                        false,
                    ))
                })?;
            answer["history"] = json!({
                "document": target_history,
                "source": source_history,
            });
        }
        Ok(answer)
    }

    /// Fill in the manifest's id for a call that plans a `manifest` effect,
    /// before an outcome names it. One port question, asked only on the
    /// failure path; an answer the port cannot give leaves the id `null`.
    fn name_manifest(&self, ledger: &mut Ledger, workspace: StoreWorkspaceId) {
        if ledger.plans(EffectKind::Manifest)
            && ledger.unnamed(EffectKind::Manifest)
            && let Ok(manifest) = self.manifest_id(workspace)
        {
            ledger.name(EffectKind::Manifest, manifest.to_storage());
        }
    }
}

/// Extraction's recovery fields: where the content went, and whether the
/// source still has it.
fn extraction_details(
    created: Option<StoreDocumentId>,
    target: Option<StoreDocumentId>,
    source: StoreDocumentId,
    source_unchanged: bool,
) -> Value {
    json!({
        "created_document_id": created.map(|id| id.to_storage()),
        "target_document_id": target.map(|id| id.to_storage()),
        "source_document_id": source.to_storage(),
        "source_unchanged": source_unchanged,
        "recovery_required": true,
    })
}

/// What an extraction whose later effects did not land tells the assistant,
/// by the prefix that did (`contracts/hosted-tools-v1.md` §2). The source is
/// always the last effect, so in every partial outcome it is unchanged.
fn extraction_recovery(
    effects: &[effects::Effect],
    target: Option<StoreDocumentId>,
    source: StoreDocumentId,
) -> Recovery {
    let saved = |kind: EffectKind| {
        effects
            .iter()
            .any(|effect| effect.effect == kind && effect.state == effects::EffectState::Saved)
    };
    // A destination whose own creation call ended partly saved is named by
    // the port's report of that call, not by `target`: the call that would
    // have handed its id back did not succeed (Cloud MCP Plan 2.3).
    let target = target.or_else(|| {
        effects
            .iter()
            .find(|effect| effect.effect == EffectKind::DestinationSeed)
            .and_then(|effect| effect.document_id.as_deref())
            .and_then(StoreDocumentId::parse)
    });
    let created = target.filter(|_| saved(EffectKind::DestinationSeed));
    let message = if saved(EffectKind::Destination) {
        "The content was copied into target_document_id, but the source was not changed, so it is in both documents. Retry the source replacement with edit_document, or remove the copy."
    } else if saved(EffectKind::Manifest) {
        "An empty page was created as target_document_id; the content was not moved and the source is unchanged. Move the content again into target_document_id, or delete the page."
    } else {
        "An empty page was created as target_document_id but is not listed yet; the content was not moved and the source is unchanged. Move the content again into target_document_id, or delete the page."
    };
    let Value::Object(details) = extraction_details(created, target, source, true) else {
        unreachable!("the details are an object")
    };
    Recovery {
        message: message.into(),
        details,
    }
}

impl LocalBackend {
    /// `create_document`: the seed, then its manifest entry, in one port call.
    ///
    /// **Keyed, always.** A key the caller leaves out is minted here, so the
    /// Store's idempotency receipt always has one; a hosted host also answers
    /// it, in every answer, so a partial or unknown outcome can always be
    /// finished by a retry (TECHNICAL §5.5). The local answer is unchanged.
    fn create_document(&self, call: &Call, a: CreateDocumentRequest) -> Result<Value, ToolError> {
        let ws = workspace(&a.workspace_id)?;
        if a.kind.as_deref().is_some_and(|kind| kind != "page") {
            return Err(ToolError::invalid(
                "create_document supports manifest kind page only",
            ));
        }
        let idempotency_key = match a.idempotency_key.as_deref() {
            Some(key) => uuid::Uuid::parse_str(key)
                .map_err(|_| ToolError::invalid("idempotency_key must be a UUID"))?
                .to_string(),
            None => uuid::Uuid::new_v4().to_string(),
        };
        if call.device {
            return self.create_keyed(call, a, ws, idempotency_key);
        }
        // Hosted: the key in every answer, refusals included.
        self.create_keyed(call, a, ws, idempotency_key.clone())
            .map_err(|mut error| {
                let mut details = match error.details.take() {
                    Some(Value::Object(details)) => details,
                    Some(other) => serde_json::Map::from_iter([("cause".to_owned(), other)]),
                    None => serde_json::Map::new(),
                };
                details.insert("idempotency_key".into(), json!(idempotency_key));
                error.details = Some(Value::Object(details));
                error
            })
    }

    fn create_keyed(
        &self,
        call: &Call,
        a: CreateDocumentRequest,
        ws: StoreWorkspaceId,
        idempotency_key: String,
    ) -> Result<Value, ToolError> {
        // The retry identity is the request as sent, before any id is
        // minted, so a replay of a request that left ids out matches.
        let request_hash = create_request_hash(&a, ws)?;
        let mut a = a;
        let created =
            local_ids::resolve_seed(&mut a.root_node_id, a.initial_operations.as_deref_mut())?;
        let root_id = match a.root_node_id.as_deref() {
            Some(value) => node(value)?,
            None => NodeId::new(),
        };
        let inline_context = self.inline_context(ws)?;
        // The seed's commits carry the creation's request hash in their
        // attribution, so a retry can recognise its first attempt from
        // Cloud's history alone (TECHNICAL §5.6): labelled from the first.
        let loro = loro::LoroDoc::new();
        let _attributed = call.attribution.map(|attribution| {
            attribution::attribute_commits(
                &loro,
                &attribution.seed_message(call.operation, &request_hash),
            )
        });
        let mut doc =
            WorkspaceDoc::create_on(loro, CoreWorkspaceId::from_uuid(ws.as_uuid()), &a.title)?;
        let mut root_value = Node::document(&a.title)?;
        root_value.id = root_id;
        let root = doc.insert(Parent::Root, root_value)?;
        let before = doc.fork_for_read();
        match a.initial_operations.as_deref() {
            Some(operations) => apply_initial_ops(&mut doc, root, operations, &inline_context)?,
            None => {
                doc.insert(Parent::Node(root), Node::paragraph("")?)?;
            }
        }
        let initial_update = doc.export_all_updates()?;
        // Its own message rather than `document`'s: an error naming
        // `document_id` when `parent_document_id` is what was wrong
        // sends somebody to check the field that is fine.
        let parent = a
            .parent_document_id
            .as_deref()
            .map(|value| {
                parse_document_ref(value)
                    .ok_or_else(|| ToolError::invalid("parent_document_id is not a UUID"))
            })
            .transpose()?;
        let kind = a.kind.as_deref().unwrap_or("page");

        let mut ledger = call.ledger();
        ledger.plan(EffectKind::Document, None);
        ledger.plan(EffectKind::Manifest, None);
        if !call.device {
            ledger.always("idempotency_key", json!(idempotency_key));
        }
        let key = idempotency_key.clone();
        // The one call here that is safe to repeat by construction: the
        // idempotency key and request hash make a second attempt a
        // replay of the first, whichever store answers it.
        let seeded = self
            .seed_document(EmbeddedSeedDocument {
                workspace: ws,
                title: a.title.clone(),
                kind: kind.to_owned(),
                parent,
                index: None,
                idempotency_key,
                request_hash,
                initial_update,
                attribution: call.message(),
            })
            .map_err(|error| {
                self.name_manifest(&mut ledger, ws);
                ledger.failed(
                    &[EffectKind::Document, EffectKind::Manifest],
                    error,
                    |_| {
                        let mut recovery = Recovery::sentence(
                            "The document was saved but is not listed yet. Retry with the same idempotency_key to finish.",
                        );
                        recovery
                            .details
                            .insert("idempotency_key".into(), json!(key));
                        recovery
                    },
                )
            })?;
        let returned = WorkspaceDoc::from_snapshot(&seeded.initial_update)?;
        if call.device && !seeded.replayed {
            let boundary = uuid::Uuid::new_v4().to_string();
            let _ = self.capture(
                ws,
                seeded.id,
                &before.doc().oplog_frontiers(),
                "mcp_before",
                Some(&boundary),
            )?;
            let _ = self.capture(
                ws,
                seeded.id,
                &returned.doc().oplog_frontiers(),
                "mcp_after",
                Some(&boundary),
            )?;
        }
        let mut answer = document_json(seeded.id, &returned)?;
        if !created.is_empty() {
            answer["created"] = Value::Object(local_ids::as_stored(created, &doc, &returned)?);
        }
        if !call.device {
            answer["idempotency_key"] = json!(key);
        }
        Ok(answer)
    }

    /// `restore_document_version`: the document forward to a history entry's
    /// state, in one effect.
    ///
    /// **The id stamps survive** (TECHNICAL §16). Restoring is a revert, and a
    /// before-entry taken before the stamps were persisted — every first edit
    /// of an unstamped document now takes one — would revert them away; so they
    /// are applied again, in memory, before the persist.
    fn restore_document_version(&self, call: &Call, a: RestoreRequest) -> Result<Value, ToolError> {
        let ws = workspace(&a.workspace_id)?;
        let doc_id = document(&a.document_id)?;
        self.ensure_readable(ws, doc_id, "document_id")?;
        let (mut editing, mut doc) = self.join_for_edit(call, ws, doc_id)?;
        validate_base(&doc, &a.base_revision)?;
        let entry_id = history(&a.entry_id)?;
        let target = self.history_snapshot(ws, entry_id)?;
        let mut ledger = call.ledger();
        ledger.plan(EffectKind::Document, Some(doc_id.to_storage()));
        let recovery = |_: &[effects::Effect]| Recovery::sentence("unreachable: one effect");
        let boundary = uuid::Uuid::new_v4().to_string();
        let _ = self.capture(
            ws,
            doc_id,
            &editing.stored,
            "restore_before",
            Some(&boundary),
        )?;
        restore_keeping_ids(&mut doc, &target, ws, doc_id)?;
        self.persist(&mut editing.session, &mut doc)
            .map_err(|error| ledger.failed(&[EffectKind::Document], error, recovery))?;
        let after = self.capture(
            ws,
            doc_id,
            &doc.doc().oplog_frontiers(),
            "restore_after",
            Some(&boundary),
        )?;
        Ok(json!({"revision": revision(&doc), "history": after}))
    }
}

/// Restore `doc` forward to `snapshot`'s state and keep the ids it carries.
///
/// `restore_snapshot_forward` reverts the whole document, `C_META` included,
/// so a target that predates the id stamps would remove them; they are applied
/// again, in memory, to ride the restore's own persist.
fn restore_keeping_ids(
    doc: &mut WorkspaceDoc,
    snapshot: &[u8],
    workspace: StoreWorkspaceId,
    document: StoreDocumentId,
) -> Result<(), ToolError> {
    doc.restore_snapshot_forward(snapshot)?;
    stamp_ids(doc, workspace, document)
}

/// Whether a manifest kind is one the read tools open: a page, or the note
/// attached to a file (ADR-277).
///
/// `read_document` and `search_documents` admit exactly this set, and every
/// write and history tool admits no more — **a client may only change what it
/// can read**, so a kind added here becomes readable and writable together.
/// `list_documents` and inline links stay narrower on purpose: a note is
/// reached through its file, never listed or linked as a page.
fn readable_kind(kind: &str) -> bool {
    kind == koru_core::explore::KIND_DOCUMENT || kind == koru_core::explore::KIND_NOTE
}

fn is_entry_trashed(entry: &DocumentEntry, entries: &[DocumentEntry]) -> bool {
    if entry.trashed_at.is_some() {
        return true;
    }
    let mut current = entry.parent;
    let mut steps = 0usize;
    while let Some(parent_id) = current {
        if steps > entries.len() {
            return false;
        }
        steps += 1;
        let Some(parent) = entries.iter().find(|candidate| candidate.id == parent_id) else {
            return false;
        };
        if parent.trashed_at.is_some() {
            return true;
        }
        current = parent.parent;
    }
    false
}

fn stamp_image_fields(
    answer: &mut Value,
    node_id: &str,
    image: &VerifiedImage,
    caption: Option<&str>,
    replayed: bool,
) {
    let Some(object) = answer.as_object_mut() else {
        return;
    };
    object.insert("node_id".into(), json!(node_id));
    object.insert("hash".into(), json!(image.hash));
    object.insert("mime".into(), json!(image.mime));
    object.insert("width".into(), json!(image.width));
    object.insert("height".into(), json!(image.height));
    object.insert("size".into(), json!(image.size));
    object.insert("caption".into(), json!(caption));
    object.insert("replayed".into(), json!(replayed));
}

impl ImageBlobStore for LocalBackend {
    fn put_image(
        &self,
        workspace_id: &str,
        bytes: Vec<u8>,
        mime: &str,
        filename: Option<&str>,
    ) -> Result<Blob, ToolError> {
        self.put_blob(workspace(workspace_id)?, bytes, mime, filename)
    }
}

impl Backend for LocalBackend {
    fn invoke(
        &self,
        context: &RequestContext,
        tool: &str,
        arguments: Value,
    ) -> Result<Value, ToolError> {
        let call = Call::new(context);
        match tool {
            "mini_app_tool" => {
                let request: koru_ai_wire::MiniAppToolRequest = from(arguments)?;
                let result = self.ai(|client| client.ai().mini_app_tool(&request))?;
                if result.is_error {
                    return Err(ToolError::invalid(
                        "The mini-app arguments were refused. Use the bounded tool schema and current workspace references.",
                    ));
                }
                Ok(result.content)
            }
            "list_chats" => {
                let request: ListChatsToolRequest = from(arguments)?;
                serde_json::to_value(self.ai(|client| client.ai().tool_list_chats(&request))?)
                    .map_err(|error| ToolError::invalid(error.to_string()))
            }
            "search_chats" => {
                let request: SearchChatsToolRequest = from(arguments)?;
                serde_json::to_value(self.ai(|client| client.ai().tool_search_chats(&request))?)
                    .map_err(|error| ToolError::invalid(error.to_string()))
            }
            "read_chat" => {
                let request: ReadChatToolRequest = from(arguments)?;
                serde_json::to_value(self.ai(|client| client.ai().tool_read_chat(&request))?)
                    .map_err(|error| ToolError::invalid(error.to_string()))
            }
            "list_workspaces" => Ok(json!({
                "workspaces": self.workspaces()?
            })),
            "list_documents" => {
                let a: WorkspaceRequest = from(arguments)?;
                let ws = workspace(&a.workspace_id)?;
                // **The Library's folders are listed, not inferred.** A page's
                // `parent` names its folder, but a folder with no page in it
                // was named by nothing, and a folder's own name by nothing at
                // all (the user, 2026-12-22). `documents` stays what it was:
                // pages only.
                let (mut documents, mut folders) = (Vec::new(), Vec::new());
                for entry in self.documents(ws)? {
                    match entry.kind.as_str() {
                        koru_core::explore::KIND_DOCUMENT => documents.push(entry),
                        koru_core::explore::KIND_FOLDER => folders.push(entry),
                        _ => {}
                    }
                }
                Ok(json!({ "documents": documents, "folders": folders }))
            }
            "search_documents" => {
                let a: SearchDocumentsRequest = from(arguments)?;
                let workspaces = a
                    .workspace_ids
                    .iter()
                    .map(|raw| workspace(raw))
                    .collect::<Result<Vec<_>, _>>()?;
                let request = SearchRequest {
                    query: SearchQuery {
                        text: a.query,
                        entity_picker: false,
                        workspaces,
                        excluded_workspaces: Vec::new(),
                        kinds: a.kinds,
                        sort: a.sort,
                        lifecycle: a.lifecycle,
                        page_size: a.page_size.unwrap_or(50).clamp(1, 200),
                        offset: a.offset.unwrap_or(0),
                        request_seq: 0,
                        tags: a.tags,
                        attributes: attribute_filters(&a.attributes)?,
                        // An agent's search is what it was: no list results
                        // and tasks as fragments of their documents. How an
                        // agent names a list is later work.
                        include_lists: false,
                        task_results: false,
                    },
                    include_facets: false,
                    recent_queries: None,
                };
                let response = self.search(request)?;
                let hits = response
                    .page
                    .hits
                    .into_iter()
                    .filter(|hit| {
                        // Pages and the notes attached to files — both ordinary
                        // documents. File hits stay out: their bytes are read
                        // through read_file, not this surface.
                        hit.document.is_some() && readable_kind(&hit.document_kind)
                    })
                    .collect::<Vec<_>>();
                Ok(json!({
                    "hits": hits,
                    "next_offset": response.page.next_offset,
                    "updating_workspaces": response.page.updating_workspaces,
                    "corrected_query": response.page.corrected_query,
                }))
            }
            "list_tasks" => {
                let a: ListTasksRequest = from(arguments)?;
                let workspaces = a
                    .workspace_ids
                    .iter()
                    .map(|raw| workspace(raw))
                    .collect::<Result<Vec<_>, _>>()?;
                let query = TaskQuery {
                    workspaces,
                    lifecycle: a.lifecycle,
                    due: a.due,
                    min_priority: a.min_priority,
                    list: a.list,
                    include_trashed: a.include_trashed,
                    sort: a.sort,
                    // Clamped rather than refused, the store's own rule: a
                    // number too large is a client being hopeful.
                    limit: a
                        .limit
                        .unwrap_or(koru_store_wire::tasks::DEFAULT_LIMIT)
                        .clamp(1, TASK_MAX_LIMIT),
                    after: a.cursor,
                    ..TaskQuery::default()
                };
                let response = self.query_tasks(&query)?;
                Ok(task_page_json(response))
            }
            "list_files" => {
                let a: WorkspaceRequest = from(arguments)?;
                let ws = workspace(&a.workspace_id)?;
                let files = self
                    .documents(ws)?
                    .into_iter()
                    .filter(|entry| entry.kind == koru_core::explore::KIND_FILE)
                    .map(|entry| self.file_json(ws, entry))
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(json!({"files": files}))
            }
            "search_files" => {
                let a: SearchFilesRequest = from(arguments)?;
                let ws = workspace(&a.workspace_id)?;
                let query = a.query.to_lowercase();
                let files = self
                    .documents(ws)?
                    .into_iter()
                    .filter(|entry| {
                        entry.kind == koru_core::explore::KIND_FILE
                            && entry.title.to_lowercase().contains(&query)
                    })
                    .take(a.limit.unwrap_or(50).min(200))
                    .map(|entry| self.file_json(ws, entry))
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(json!({"files": files}))
            }
            "get_file" => {
                let a: FileRequest = from(arguments)?;
                let ws = workspace(&a.workspace_id)?;
                let id = document(&a.file_id)?;
                let entry = self.ensure_file(ws, id)?;
                self.file_json(ws, entry)
            }
            external_folders::LIST_FOLDERS
            | external_folders::LIST_ENTRIES
            | external_folders::READ
            | external_folders::SEARCH
            | external_folders::WRITE
            | external_folders::CREATE_FOLDER
            | external_folders::RENAME
            | external_folders::RECYCLE => self.invoke_external_folders(tool, arguments),
            "read_file" => {
                use base64::Engine as _;
                let a: ReadFileRequest = from(arguments)?;
                let ws = workspace(&a.workspace_id)?;
                let id = document(&a.file_id)?;
                let entry = self.ensure_file(ws, id)?;
                let metadata = self.file_json(ws, entry)?;
                let hash = metadata
                    .get("hash")
                    .and_then(Value::as_str)
                    .ok_or_else(|| ToolError::invalid("file has no blob hash"))?;
                let hash = koru_store_core::model::BlobHash::parse(hash)?;
                let bytes = self.get_blob(ws, &hash)?;
                let offset = a.offset.unwrap_or(0).min(bytes.len());
                let length = a.length.unwrap_or(1024 * 1024).min(1024 * 1024);
                let end = offset.saturating_add(length).min(bytes.len());
                Ok(json!({
                    "file": metadata,
                    "offset": offset,
                    "length": end - offset,
                    "total_bytes": bytes.len(),
                    "eof": end == bytes.len(),
                    "base64": base64::engine::general_purpose::STANDARD.encode(&bytes[offset..end]),
                }))
            }
            "read_document" => {
                let a: DocumentRequest = from(arguments)?;
                let ws = workspace(&a.workspace_id)?;
                let doc_id = document(&a.document_id)?;
                // A file's note is an ordinary document and reads through the
                // same projection; the note's id comes from the file's
                // `note_id`, never from a listing.
                self.ensure_readable(ws, doc_id, "document_id")?;
                let (_, doc) = self.join(ws, doc_id)?;
                Ok(document_json(doc_id, &doc)?)
            }
            // The document view's wait (`apps`): answer when the document
            // is no longer at the revision the view holds, or after
            // `WATCH_SECONDS`. The contract has no push, so this is how a
            // view hears of a change without asking on a clock: one call
            // held open, on the room every other reader of the document is
            // in. A host with no room to wait in says so.
            apps::WATCH_DOCUMENT => {
                let a: WatchRequest = from(arguments)?;
                let ws = workspace(&a.workspace_id)?;
                let doc_id = document(&a.document_id)?;
                self.ensure_readable(ws, doc_id, "document_id")?;
                let (mut session, mut doc) = self.join(ws, doc_id)?;
                let deadline = Instant::now() + Duration::from_secs(apps::WATCH_SECONDS);
                let answer = loop {
                    let now = revision(&doc);
                    if now != a.revision {
                        break Ok(json!({ "changed": true, "revision": now }));
                    }
                    let DocumentSession::Remote(remote) = &mut session else {
                        break Err(ToolError {
                            code: "tool_not_available".into(),
                            message: "this Koru host cannot wait for a change".into(),
                            details: None,
                        });
                    };
                    if Instant::now() >= deadline {
                        break Ok(json!({ "changed": false, "revision": now }));
                    }
                    if let Err(error) = remote.drain(&mut doc) {
                        break Err(error.into());
                    }
                    std::thread::sleep(Duration::from_millis(50));
                };
                session.leave();
                answer
            }
            // The document view's images (`apps`): one image block, scaled
            // for display. In no router and no catalog; only a view asks.
            apps::READ_IMAGE => {
                use base64::Engine as _;
                let a: ImageRequest = from(arguments)?;
                let ws = workspace(&a.workspace_id)?;
                let doc_id = document(&a.document_id)?;
                let id = node(&a.node_id)?;
                self.ensure_readable(ws, doc_id, "document_id")?;
                let (_, doc) = self.join(ws, doc_id)?;
                let stale = || ToolError {
                    code: "stale_node".into(),
                    message: format!("node {} is not in this document", id.to_storage()),
                    details: Some(json!({"node_id": id.to_storage(), "retry": "read_document"})),
                };
                let value = doc.read(id).map_err(|_| stale())?;
                let (Kind::Image | Kind::Canvas, Content::Blob { hash, mime, .. }) =
                    (value.kind, &value.content)
                else {
                    return Err(ToolError::invalid("node_id is not an image block"));
                };
                let hash = koru_store_core::model::BlobHash::parse(&hash.0)?;
                let preview = apps::image_preview(self.get_blob(ws, &hash)?, mime)?;
                Ok(json!({
                    "node_id": id.to_storage(),
                    "mime": preview.mime,
                    "width": preview.width,
                    "height": preview.height,
                    "base64": base64::engine::general_purpose::STANDARD.encode(&preview.bytes),
                }))
            }
            "create_document" => {
                let a: CreateDocumentRequest = from(arguments)?;
                self.create_document(&call, a)
            }
            "ensure_file_note" => {
                let a: FileRequest = from(arguments)?;
                let ws = workspace(&a.workspace_id)?;
                let file = document(&a.file_id)?;
                // The store refuses anything that is not a file; that refusal
                // is the tool's error, not a separate guard here.
                let (note, created) = self.ensure_file_note(ws, file)?;
                Ok(json!({
                    "note_id": note.to_storage(),
                    "created": created,
                }))
            }
            "edit_document" => {
                let a: EditDocumentRequest = from(arguments)?;
                self.edit_document(&call, a)
            }
            "list_task_lists" => {
                let a: WorkspaceRequest = from(arguments)?;
                self.list_task_lists(a)
            }
            "create_task_list" => {
                let a: CreateTaskListRequest = from(arguments)?;
                self.create_task_list(&call, a)
            }
            "update_task_list" => {
                let a: UpdateTaskListRequest = from(arguments)?;
                self.update_task_list(&call, a)
            }
            "create_task" => {
                let a: CreateTaskRequest = from(arguments)?;
                self.create_task(&call, a)
            }
            "update_task" => {
                let a: UpdateTaskRequest = from(arguments)?;
                self.update_task(&call, a)
            }
            "delete_task" => {
                let a: DeleteTaskRequest = from(arguments)?;
                self.delete_task(&call, a)
            }
            "create_image_upload" => {
                let a: CreateImageUploadRequest = from(arguments)?;
                self.create_image_upload(context, a)
            }
            "add_image" => {
                let a: AddImageRequest = from(arguments)?;
                self.add_image(&call, context, a)
            }
            "replace_image" => {
                let a: ReplaceImageRequest = from(arguments)?;
                self.replace_image(&call, context, a)
            }
            "extract_to_document" => {
                let a: ExtractToDocumentRequest = from(arguments)?;
                self.extract_to_document(&call, a)
            }
            "save_document_version" => {
                let a: SaveVersionRequest = from(arguments)?;
                let ws = workspace(&a.workspace_id)?;
                let doc_id = document(&a.document_id)?;
                self.ensure_readable(ws, doc_id, "document_id")?;
                let (_, doc) = self.join(ws, doc_id)?;
                let request = CaptureHistory {
                    reason: "manual".into(),
                    frontiers: Some(doc.doc().oplog_frontiers().encode()),
                    label: a.label,
                    message: a.message,
                    boundary: None,
                };
                let entry = self.capture_history(ws, doc_id, request)?;
                Ok(serde_json::to_value(entry).unwrap_or(Value::Null))
            }
            "list_document_versions" => {
                let a: DocumentRequest = from(arguments)?;
                let ws = workspace(&a.workspace_id)?;
                let doc_id = document(&a.document_id)?;
                self.ensure_readable(ws, doc_id, "document_id")?;
                let query = HistoryQuery {
                    limit: Some(200),
                    ..Default::default()
                };
                let page = self.history(ws, doc_id, query)?;
                Ok(serde_json::to_value(page).unwrap_or(Value::Null))
            }
            "compare_document_versions" => {
                // **The one history tool not gated by kind, because it cannot
                // be here.** It names two history entries and no document,
                // and the store's history-snapshot route answers bytes alone,
                // so this bridge cannot tell whose entries they are. Every
                // tool that hands an entry id to a client is gated, which is
                // what keeps one of an unreadable kind out of an MCP client's
                // hands; closing it outright is docs/mcp/BACKLOG.md's.
                let a: CompareRequest = from(arguments)?;
                let ws = workspace(&a.workspace_id)?;
                let left_id = history(&a.left_entry_id)?;
                let right_id = history(&a.right_entry_id)?;
                let left = self.history_snapshot(ws, left_id)?;
                let right = self.history_snapshot(ws, right_id)?;
                let diff = koru_history::compare(
                    &koru_history::SemanticDocument::from_snapshot(&left)?,
                    &koru_history::SemanticDocument::from_snapshot(&right)?,
                );
                Ok(diff_json(&diff))
            }
            "restore_document_version" => {
                let a: RestoreRequest = from(arguments)?;
                self.restore_document_version(&call, a)
            }
            _ => Err(ToolError::invalid("unknown tool")),
        }
    }

    fn doctor(&self) -> Result<Value, ToolError> {
        let status = self.status()?;
        Ok(
            json!({"ok": true, "api_version": status.api_version, "capabilities": status.capabilities,
            "history": status.capabilities.iter().any(|c| c == "document-history-v1")}),
        )
    }
}

fn ai_tool_error(error: koru_ai_wire::Failure) -> ToolError {
    ToolError {
        code: error.code,
        message: error.message,
        details: (!error.details.is_empty()).then(|| json!(error.details)),
    }
}

#[derive(Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct WorkspaceRequest {
    /// UUID of the workspace returned by `list_workspaces`.
    workspace_id: String,
}
#[derive(Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct DocumentationRequest {
    /// `koru://docs/essentials`, the short form; `koru://docs/model`, the
    /// contract's table of contents (never the whole contract, which is more
    /// than some agents can take back from one call); or
    /// `koru://docs/model/<slug>`, one section. Absent means the essentials,
    /// or the contract when `section` is given, so the cheapest call is the
    /// right first one.
    #[serde(default)]
    uri: Option<String>,
    /// With `koru://docs/model`: one `##` section by the slug its table of
    /// contents lists (`creating-a-complete-document`), with its `###`
    /// children; a `###` slug answers that subsection alone.
    #[serde(default)]
    section: Option<String>,
}

impl DocumentationRequest {
    /// The resource this asks for once the defaults are applied.
    fn uri(&self) -> &str {
        match (&self.uri, &self.section) {
            (Some(uri), _) => uri,
            (None, Some(_)) => MODEL_RESOURCE_URI,
            (None, None) => ESSENTIALS_RESOURCE_URI,
        }
    }
}
#[derive(Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct DocumentRequest {
    /// UUID of the workspace returned by `list_workspaces`.
    workspace_id: String,
    /// UUID of the document returned by `list_documents`.
    document_id: String,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WatchRequest {
    workspace_id: String,
    document_id: String,
    /// The revision the view holds, from `read_document` or its last save.
    revision: String,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ImageRequest {
    workspace_id: String,
    document_id: String,
    /// The image block, as `read_document` names it.
    node_id: String,
}
#[derive(Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct FileRequest {
    /// UUID of the workspace returned by `list_workspaces`.
    workspace_id: String,
    /// UUID returned by `list_files` or `search_files`.
    file_id: String,
}
#[derive(Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct SearchFilesRequest {
    workspace_id: String,
    /// Case-insensitive filename fragment.
    query: String,
    /// At most 200. Defaults to 50.
    limit: Option<usize>,
}
/// One typed attribute filter, in the shape `read_document` already reports
/// values in.
///
/// **`kinds` is required and is not a hint.** A stored value is compared only
/// against a filter that names its kind, which is what keeps the three
/// temporal types apart: a `date` due and a `datetime_zoned` due are different
/// questions, and a window naming one does not answer the other. Name every
/// kind the question covers — a due window usually means both.
#[derive(Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct AttrFilterArg {
    /// `koru.due`, `koru.priority`, `koru.color`, or a workspace's own key.
    key: String,
    /// `is`, `one_of`, `before`, `after`, `between`, `exists`, `missing`.
    op: String,
    /// Empty for `exists`/`missing`, one for `is`/`before`/`after`, two for
    /// `between`, any number for `one_of`.
    #[serde(default)]
    values: Vec<String>,
    /// The same operands again in **epoch milliseconds**, for the kinds that
    /// compare as numbers. Same count and same order as `values`.
    ///
    /// Give this whenever `kinds` names `datetime_zoned` beside a text kind: a
    /// calendar day and an instant are compared through different columns, so
    /// `values: ["2026-09-10"]` alone answers for all-day deadlines and
    /// silently omits every timed one.
    #[serde(default)]
    numeric_values: Vec<String>,
    /// `date`, `datetime_floating`, `datetime_zoned`, `number`, `bool`, `ref`,
    /// `url`, `text`, `select`.
    kinds: Vec<String>,
}

/// Turn the tool's filter arguments into wire filters, refusing what cannot
/// mean anything.
///
/// **A filter naming no kinds is refused rather than answered.** It would
/// match nothing, and an empty page reads as a fact about the workspace when
/// it is really a fact about the question — an error naming the kinds it could
/// have used is something an agent can act on; a silence is not.
fn attribute_filters(args: &[AttrFilterArg]) -> Result<Vec<AttrFilter>, ToolError> {
    args.iter()
        .map(|filter| {
            if filter.kinds.is_empty() {
                return Err(ToolError::invalid(format!(
                    "attribute filter on {} names no kinds; say which of date, \
                     datetime_floating, datetime_zoned, number, bool, ref, url, text \
                     or select it applies to",
                    filter.key,
                )));
            }
            let op = match filter.op.as_str() {
                "is" => AttrOp::Is,
                "one_of" => AttrOp::OneOf,
                "before" => AttrOp::Before,
                "after" => AttrOp::After,
                "between" => AttrOp::Between,
                "exists" => AttrOp::Exists,
                "missing" => AttrOp::Missing,
                other => {
                    return Err(ToolError::invalid(format!(
                        "unknown attribute operator {other}; use is, one_of, before, \
                         after, between, exists or missing"
                    )));
                }
            };
            Ok(AttrFilter {
                key: filter.key.clone(),
                op,
                values: filter.values.clone(),
                numeric_values: filter.numeric_values.clone(),
                kinds: filter.kinds.clone(),
            })
        })
        .collect()
}

#[derive(Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct SearchDocumentsRequest {
    /// Text to find in document titles, blocks, attributes, and breadcrumbs.
    query: String,
    /// Workspaces to search. Empty means every workspace authorized for this caller.
    #[serde(default)]
    workspace_ids: Vec<String>,
    /// Optional Koru block-kind filters such as paragraph, task, or code.
    #[serde(default)]
    kinds: Vec<String>,
    /// Live documents by default; trash or all may be requested explicitly.
    #[serde(default)]
    lifecycle: LifecycleFilter,
    /// Relevance by default; observed_modified or last_used_workspace are also available.
    #[serde(default)]
    sort: SearchSort,
    /// Number of indexed candidates to inspect, clamped to 1..=200.
    page_size: Option<usize>,
    /// Candidate offset returned by the previous page.
    offset: Option<usize>,
    /// Tag **names**, not ids. A name matches its descendants: `fun` matches
    /// `fun/home`.
    #[serde(default)]
    tags: Vec<String>,
    /// Attribute filters. Filter on a definition's key; do not guess one.
    #[serde(default)]
    attributes: Vec<AttrFilterArg>,
}
/// What `list_tasks` accepts — the useful subset of the store's `TaskQuery`.
///
/// **A subset, deliberately.** The wire query also carries `has`, `missing`,
/// `tags`, an exact `priority`, `group_by` and `overdue`; those exist for a
/// Tasks *view* drawing rails and counts, and an agent asking *what is
/// outstanding* has `search_documents` for the tag and key questions it can
/// already ask. Every field here is optional and absence means no constraint.
#[derive(Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct ListTasksRequest {
    /// Workspaces to list from. Empty means every workspace authorized for this
    /// caller.
    #[serde(default)]
    workspace_ids: Vec<String>,
    /// `open` (the default), `completed`, or `all`. A task carrying no stored
    /// state is open, so a due date alone is an open task.
    #[serde(default)]
    lifecycle: TaskLifecycleFilter,
    /// Which deadlines match, stated **per temporal type**: `dates` compares
    /// calendar days and floating wall clocks, `instants` compares zoned
    /// instants in epoch milliseconds. Naming only one leaves the other kind
    /// out, exactly as it does in a `search_documents` attribute filter.
    #[serde(default)]
    due: Option<DueFilter>,
    /// Only tasks whose `koru.priority` is this token or more important, in the
    /// semantic order `low < medium < high < urgent` — never the alphabetic one.
    min_priority: Option<String>,
    /// Only tasks in this list, as the `koru.list` id a row reports. Ids, never
    /// names: renaming a list must not change what a saved query matches.
    list: Option<String>,
    /// Also return tasks sitting in their own document's bin, each flagged with
    /// `in_trash`. Off by default. It does not govern binned *documents*: those
    /// rows always come back, flagged with `document_trashed`.
    #[serde(default)]
    include_trashed: bool,
    /// `due` (the default, soonest first and undated last), `priority`, or
    /// `modified`.
    #[serde(default)]
    sort: TaskSort,
    /// Rows per page, clamped to 1..=500.
    limit: Option<usize>,
    /// The `task:` reference the previous page ended on, from `next_after`.
    /// Keyset paging, never an offset — see `restarted`.
    cursor: Option<String>,
}

/// What `update_task` accepts: a task as `list_tasks` names it, and the
/// changes to make to it.
///
/// **No `base_revision`.** `list_tasks` reads the store's read model and opens
/// no document, so it has no revision to hand back, and requiring one would
/// send a tasks-only agent to a tool its bridge does not serve. The
/// precondition is `expected` instead — the row's `title`, which is what makes
/// a stale identity fail rather than complete the wrong half of a split row —
/// and the server edits at the revision it has just read.
///
/// Each change is absent (leave it), `null` (clear it — `due`, `priority` and
/// `list` only) or a value. At least one is required.
#[derive(Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct CreateTaskListRequest {
    /// Workspace UUID that owns the task list.
    workspace_id: String,
    /// Display name of the task list (unique among live siblings).
    name: String,
    /// Optional accent color token: `red`, `orange`, `yellow`, `green`, `teal`,
    /// `blue`, `purple`, `pink` or `gray`. Omit or null for the default swatch.
    #[serde(default)]
    color: Option<String>,
    /// Optional parent `list_id` UUID to nest this list under an existing list.
    #[serde(default)]
    parent_list_id: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct UpdateTaskListRequest {
    /// Workspace UUID that owns the task list.
    workspace_id: String,
    /// Task list UUID from `list_task_lists` or `create_task_list`.
    list_id: String,
    /// New display name for the task list.
    #[serde(default)]
    name: Option<String>,
    /// Accent color token (`red`, `orange`, `yellow`, `green`, `teal`, `blue`,
    /// `purple`, `pink`, `gray`); `null` clears to the default swatch, absent
    /// leaves it unchanged.
    #[serde(
        default,
        deserialize_with = "set_or_clear",
        skip_serializing_if = "Option::is_none"
    )]
    color: Option<Option<String>>,
}

#[derive(Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct CreateTaskRequest {
    /// Workspace UUID to create the standalone task in.
    workspace_id: String,
    /// Task title text.
    title: String,
    /// Optional deadline: `{type: "date", value: "YYYY-MM-DD"}` or
    /// `{type: "datetime_zoned", instant_ms, timezone}`.
    #[serde(default)]
    due: Option<TaskDue>,
    /// Optional priority: `low`, `medium`, `high` or `urgent`.
    #[serde(default)]
    priority: Option<TaskPriority>,
    /// Optional `list_id` UUID from `list_task_lists` or `create_task_list` to
    /// add this task to that task list.
    #[serde(default)]
    list: Option<String>,
    /// Optional accent color token (`red`, `orange`, `yellow`, `green`, `teal`,
    /// `blue`, `purple`, `pink`, `gray`).
    #[serde(default)]
    color: Option<String>,
    /// Optional tag names to apply to the task (created in the workspace tag
    /// table if absent).
    #[serde(default)]
    tags: Option<Vec<String>>,
    /// Pin this task to Today (`true`) when creating it.
    #[serde(default)]
    today: Option<bool>,
    /// Mark this task completed (`true`) when creating it.
    #[serde(default)]
    done: Option<bool>,
}

#[derive(Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct DeleteTaskRequest {
    /// The row's `workspace_id`.
    workspace_id: String,
    /// The row's `document_id`.
    document_id: String,
    /// The row's `node_id`.
    node_id: String,
    /// The row's `title`, or the node's exact text from `read_document`.
    /// Ignored on an image or a file, which has no text to compare.
    expected: String,
}

#[derive(Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct UpdateTaskRequest {
    /// The row's `workspace_id`.
    workspace_id: String,
    /// The row's `document_id`.
    document_id: String,
    /// The row's `node_id`.
    node_id: String,
    /// The row's `title`, or the node's exact text from `read_document`.
    /// Ignored on an image or a file, which has no text to compare.
    expected: String,
    /// Optional replacement task title text.
    #[serde(default)]
    title: Option<String>,
    /// Complete (`true`) or reopen (`false`): `set_done`'s lifecycle.
    #[serde(default)]
    done: Option<bool>,
    /// The deadline, in a shape `list_tasks` reports; `null` clears it and
    /// keeps the task.
    #[serde(
        default,
        deserialize_with = "set_or_clear",
        skip_serializing_if = "Option::is_none"
    )]
    due: Option<Option<TaskDue>>,
    /// `low`, `medium`, `high` or `urgent`; `null` clears it.
    #[serde(
        default,
        deserialize_with = "set_or_clear",
        skip_serializing_if = "Option::is_none"
    )]
    priority: Option<Option<TaskPriority>>,
    /// A `koru.list` id, as a row's `list` reports it; `null` takes the task
    /// out of its list.
    #[serde(
        default,
        deserialize_with = "set_or_clear",
        skip_serializing_if = "Option::is_none"
    )]
    list: Option<Option<String>>,
    /// Accent color token (`red`, `orange`, `yellow`, `green`, `teal`, `blue`,
    /// `purple`, `pink`, `gray`); `null` clears it.
    #[serde(
        default,
        deserialize_with = "set_or_clear",
        skip_serializing_if = "Option::is_none"
    )]
    color: Option<Option<String>>,
    /// Pin to (`true`) or unpin from (`false`) Today.
    #[serde(default)]
    today: Option<bool>,
}

/// A deadline `update_task` writes: the two of [`AttributeValue`]'s shapes
/// `koru.due` takes. A floating wall clock is not one of them (ADR-183), so it
/// is not offered here rather than offered and refused.
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
#[schemars(inline)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum TaskDue {
    Date { value: String },
    DatetimeZoned { instant_ms: i64, timezone: String },
}

impl From<TaskDue> for AttributeValue {
    fn from(due: TaskDue) -> Self {
        match due {
            TaskDue::Date { value } => Self::Date { value },
            TaskDue::DatetimeZoned {
                instant_ms,
                timezone,
            } => Self::DatetimeZoned {
                instant_ms,
                timezone,
            },
        }
    }
}

/// `koru.priority`'s tokens, in their semantic order.
#[derive(Debug, Copy, Clone, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
enum TaskPriority {
    Low,
    Medium,
    High,
    Urgent,
}

impl TaskPriority {
    fn token(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Urgent => "urgent",
        }
    }
}

#[derive(Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct ReadFileRequest {
    workspace_id: String,
    file_id: String,
    /// Byte offset. Defaults to zero.
    offset: Option<usize>,
    /// Number of bytes, capped at 1 MiB per call.
    length: Option<usize>,
}
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct CreateDocumentRequest {
    /// UUID of the workspace returned by `list_workspaces`.
    workspace_id: String,
    /// Text of the document-title root.
    title: String,
    /// Manifest kind. Defaults to `page`.
    kind: Option<String>,
    /// UUID of the document to nest this one under, from `list_documents`.
    /// Absent means the workspace root. Nesting is a manifest relationship
    /// between two documents, not a body edit: a document is never a node
    /// inside another document's tree.
    parent_document_id: Option<String>,
    /// Stable retry key. Reusing it with the same request replays the original
    /// success for seven days; reusing it with different input is an error.
    idempotency_key: Option<String>,
    /// The document-title root's id: a fresh UUID, a local name the seed's
    /// inserts use as `parent_id`, or absent. Absent with
    /// `initial_operations`, the title node is the local name `root`; the
    /// server mints the UUID either way (`local_ids`).
    root_node_id: Option<String>,
    /// A non-empty atomic seed batch. When present, Koru does not add its
    /// ordinary blank paragraph.
    initial_operations: Option<Vec<InitialOperation>>,
}
#[derive(Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct SaveVersionRequest {
    workspace_id: String,
    document_id: String,
    label: Option<String>,
    message: Option<String>,
}
#[derive(Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct CompareRequest {
    workspace_id: String,
    left_entry_id: String,
    right_entry_id: String,
}
#[derive(Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct RestoreRequest {
    workspace_id: String,
    document_id: String,
    entry_id: String,
    base_revision: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct EditDocumentRequest {
    /// UUID of the workspace returned by `list_workspaces`.
    workspace_id: String,
    /// UUID of the document returned by `list_documents`.
    document_id: String,
    /// Opaque revision returned by the latest `read_document` call.
    base_revision: String,
    /// Semantic edits applied atomically in this order.
    operations: Vec<EditOperation>,
}

/// The most image bytes one upload accepts, decoded. The bytes travel on the
/// upload `PUT`, not in a tool argument.
const MAX_IMAGE_BYTES: usize = 8 * 1024 * 1024;

#[derive(Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct CreateImageUploadRequest {
    /// UUID of the workspace returned by `list_workspaces`.
    workspace_id: String,
    /// Blob filename metadata. Not the caption, and not a path.
    #[serde(default)]
    name: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct AddImageRequest {
    /// UUID of the workspace returned by `list_workspaces`.
    workspace_id: String,
    /// UUID of the document the image goes into.
    document_id: String,
    /// The opaque `revision` of the latest `read_document`.
    base_revision: String,
    /// The completed upload from `create_image_upload`. Not a hash and not bytes.
    upload_id: String,
    /// The new image block's id: a fresh UUID, or absent for the server to
    /// mint one, which the answer's `node_id` carries. Send a UUID when a
    /// lost response must not insert the image twice.
    #[serde(default)]
    node_id: Option<String>,
    /// The document-title node, or the block the image nests under.
    parent_id: String,
    /// A sibling to place it after; null means first.
    after_node_id: Option<String>,
    /// The image node's `metadata.name`. Omit for no name.
    #[serde(default)]
    caption: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct ReplaceImageRequest {
    workspace_id: String,
    document_id: String,
    base_revision: String,
    /// The completed upload that replaces the image's bytes.
    upload_id: String,
    /// The existing image block.
    node_id: String,
    /// Sets `metadata.name` when present. Omit to leave the name.
    #[serde(default)]
    caption: Option<String>,
}

/// What an image's bytes are, read from their header.
#[derive(Debug)]
struct SniffedImage {
    mime: &'static str,
    width: u32,
    height: u32,
}

/// Decide that `bytes` are an image Koru shows, from the bytes and not from
/// anything the caller claimed: the format is the header's, the size is the
/// header's, and anything else — a script, an SVG, a truncated file — is
/// refused with the reason.
/// Most pixels an image may hold, decoded: 40 million (a 6,300 x 6,300 photo).
const MAX_IMAGE_PIXELS: u64 = 40_000_000;

fn sniff_image(bytes: &[u8]) -> Result<SniffedImage, ToolError> {
    if bytes.is_empty() {
        return Err(ToolError::invalid("data_base64 holds no bytes"));
    }
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(ToolError::invalid(format!(
            "the image is {} bytes; add_image takes at most {MAX_IMAGE_BYTES}",
            bytes.len()
        )));
    }
    let mime = match image::guess_format(bytes) {
        Ok(image::ImageFormat::Png) => "image/png",
        Ok(image::ImageFormat::Jpeg) => "image/jpeg",
        Ok(image::ImageFormat::Gif) => "image/gif",
        Ok(image::ImageFormat::WebP) => "image/webp",
        _ => {
            return Err(ToolError::invalid(
                "the bytes are not a PNG, JPEG, GIF or WebP image",
            ));
        }
    };
    let (width, height) = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| ToolError::invalid("the image header cannot be read"))?
        .into_dimensions()
        .map_err(|_| ToolError::invalid("the image is damaged: its size cannot be read"))?;
    if width == 0 || height == 0 {
        return Err(ToolError::invalid("the image has no area"));
    }
    // **Decode it all, not just the header.** The header is the first few
    // bytes; an image a model copied out character by character can have one
    // wrong in the pixel data and still read as a perfectly good PNG here,
    // then draw as noise or not at all. Refusing it now, with the reason, lets
    // the caller resend instead of leaving a broken picture in the document.
    // The area is bounded first so a tiny file cannot ask for a huge buffer.
    if u64::from(width) * u64::from(height) > MAX_IMAGE_PIXELS {
        return Err(ToolError::invalid(format!(
            "the image is {width}x{height}; add_image takes at most {MAX_IMAGE_PIXELS} pixels"
        )));
    }
    image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| ToolError::invalid("the image header cannot be read"))?
        .decode()
        .map_err(|error| {
            ToolError::invalid(format!(
                "the image data is damaged ({error}); the bytes were probably altered in transit, so send the image again"
            ))
        })?;
    Ok(SniffedImage {
        mime,
        width,
        height,
    })
}

#[derive(Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct ExtractToDocumentRequest {
    /// UUID of the workspace containing both source and destination.
    workspace_id: String,
    /// UUID of the source document returned by `list_documents`.
    source_document_id: String,
    /// Opaque revision returned by the latest source `read_document` call.
    base_revision: String,
    /// UUID of the complete source block subtree to extract.
    source_node_id: String,
    /// UUIDs of further complete subtrees moved with it, in order. One trail
    /// pill replaces the whole set, at `source_node_id`'s position. None may
    /// be an ancestor of another or of `source_node_id`.
    #[serde(default)]
    extra_source_node_ids: Vec<String>,
    /// Exact current text of the `source_node_id` node.
    expected: String,
    /// Title of a **new** top-level Store document to create and move into.
    /// Exactly one of this and `target_document_id`.
    #[serde(default)]
    new_document_title: Option<String>,
    /// UUID of an **existing** destination document; the content lands at its
    /// top. Must differ from `source_document_id`.
    #[serde(default)]
    target_document_id: Option<String>,
    /// UUID of a heading (or any block) in the destination; the content lands
    /// first under it instead of at the top, and the trail pill deep-links to
    /// it. Only meaningful with `target_document_id`; silently falls back to
    /// the top when it no longer resolves.
    #[serde(default)]
    under_node_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
#[schemars(inline)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum InlineValue {
    /// A `/document` pill pointing at a real Store document.
    Document {
        /// UUID returned by `list_documents` or `create_document`.
        document_id: String,
        /// Optional UUID of one block inside that document, to open it at.
        ///
        /// **Caller-asserted, and deliberately not validated.** Checking that
        /// the node lives in that document would mean loading the document's
        /// CRDT state, which this context does not have; and an unresolvable
        /// node degrades to opening the document, which is what a stale
        /// reference already promises.
        node_id: Option<String>,
        /// Optional fallback caption used while the target is not loaded.
        label: Option<String>,
    },
    /// A routed attachment pill pointing at a first-class workspace file.
    Attachment {
        /// UUID returned by `list_files` or `search_files`.
        file_id: String,
        /// Optional fallback caption; defaults to the stored filename.
        label: Option<String>,
    },
    /// A web-address link pill: the caption is what the page shows, the URL
    /// is what a click opens. `http`, `https` or `mailto` only.
    Link {
        /// The address, at most 2,048 characters, with no spaces or control
        /// characters.
        url: String,
        /// The caption; defaults to the address itself.
        label: Option<String>,
    },
}

/// Longest address a link carries.
const MAX_LINK_URL: usize = 2_048;
/// Longest caption a link carries.
const MAX_LINK_LABEL: usize = 200;

/// The link pill's attribute for `url`, refused with the reason when the
/// address is not one a page should hold: the scheme is the whole of the
/// safety rule (`javascript:`, `file:` and `data:` are how a document becomes
/// an attack), so it is an allowlist, not a blocklist.
fn link_attr(url: &str, label: Option<&str>) -> Result<Attr, ToolError> {
    let url = url.trim();
    let lower = url.to_ascii_lowercase();
    let allowed = ["http://", "https://", "mailto:"]
        .iter()
        .any(|scheme| lower.starts_with(scheme));
    if !allowed {
        return Err(ToolError::invalid(
            "a link's url must start with http://, https:// or mailto:",
        ));
    }
    if url.len() > MAX_LINK_URL || url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(ToolError::invalid(format!(
            "a link's url is at most {MAX_LINK_URL} characters with no spaces or control characters"
        )));
    }
    match label.map(str::trim).filter(|label| !label.is_empty()) {
        Some(label) => {
            if label.chars().count() > MAX_LINK_LABEL || label.chars().any(char::is_control) {
                return Err(ToolError::invalid(format!(
                    "a link's label is at most {MAX_LINK_LABEL} characters with no control characters"
                )));
            }
            Ok(Attr::labelled(
                "link",
                AttrValue::Url(url.to_owned()),
                label,
            ))
        }
        None => Ok(Attr::new("link", AttrValue::Url(url.to_owned()))),
    }
}

/// A typed attribute value, in **exactly the shapes `read_document` emits**.
///
/// That symmetry is the contract, not a coincidence: a tool that reads a due
/// date off one task can write the same JSON onto another without knowing what
/// a `ZonedDateTime` is. Every variant here is one of `attr_json`'s, spelled
/// the same way, and `attribute_round_trips_through_read_and_write` holds the
/// two functions against each other.
///
/// The three temporal shapes are three types and never one with an optional
/// zone — see [`docs/architecture/TIME.md`](../../../docs/architecture/TIME.md) and ADR-183. The two
/// shapes `read_document` emits that are **not** here, `document` and `ref`,
/// are inline objects: they are written with `insert_inline`, which builds the
/// anchor and the mark that make them one semantic thing.
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
#[schemars(inline)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum AttributeValue {
    /// A calendar date, strictly `YYYY-MM-DD`. Never an instant: `2026-08-30`
    /// is August 30 in every timezone.
    Date {
        value: String,
    },
    /// A wall clock with no zone, `YYYY-MM-DDTHH:MM:SS`. What a **personal**
    /// timed value takes — it follows the person rather than a place.
    DatetimeFloating {
        wall: String,
    },
    /// An instant plus the zone it was meant in. What a **shared** timed value
    /// such as `koru.due` takes, so collaborators agree on one moment.
    DatetimeZoned {
        /// Epoch milliseconds, UTC.
        instant_ms: i64,
        /// An IANA zone name (`Europe/Zurich`), never a `+02:00` offset: a
        /// stored offset is a wrong answer after the next daylight change.
        timezone: String,
    },
    /// Free text — and also the form a `select` token (`high`, `teal`) and a
    /// `koru.tag` value (a tag id) take.
    Text {
        value: String,
    },
    Number {
        value: f64,
    },
    Bool {
        value: bool,
    },
    Url {
        value: String,
    },
}

impl AttributeValue {
    fn to_core(&self) -> Result<AttrValue, ToolError> {
        Ok(match self {
            Self::Date { value } => AttrValue::Date(
                DateOnly::parse(value)
                    .ok_or_else(|| ToolError::invalid("a date value must be exactly YYYY-MM-DD"))?,
            ),
            Self::DatetimeFloating { wall } => {
                AttrValue::FloatingDateTime(FloatingDateTime::parse(wall).ok_or_else(|| {
                    ToolError::invalid("a datetime_floating wall must be YYYY-MM-DDTHH:MM:SS")
                })?)
            }
            Self::DatetimeZoned {
                instant_ms,
                timezone,
            } => AttrValue::ZonedDateTime(ZonedDateTime::new(
                *instant_ms,
                TimeZoneName::parse(timezone).ok_or_else(|| {
                    ToolError::invalid(
                        "a datetime_zoned timezone must be an IANA zone name, never an offset",
                    )
                })?,
            )),
            Self::Text { value } => AttrValue::Text(value.clone()),
            Self::Number { value } => AttrValue::Number(*value),
            Self::Bool { value } => AttrValue::Bool(*value),
            Self::Url { value } => AttrValue::Url(value.clone()),
        })
    }
}

/// A field that is **absent**, **null** or **a value**, which `Option<T>` alone
/// cannot tell apart: serde reads absent and null both as `None`. On a field
/// that also carries `#[serde(default)]`, absent stays `None` and anything
/// present is wrapped: `Some(None)` for `null`, `Some(Some(value))` otherwise.
/// Used where leaving a field alone and restoring its default are different
/// requests, as they are for a callout's icon and color.
fn set_or_clear<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
#[schemars(inline)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum EditOperation {
    /// Replace all text in one existing node. `expected` protects against
    /// overwriting a concurrent edit even within the requested base revision.
    ReplaceText {
        /// UUID of the existing node to edit.
        node_id: String,
        /// Exact current text returned by `read_document`.
        expected: String,
        /// Complete replacement text.
        text: String,
    },
    /// Insert a semantic inline object into an existing text node. Koru builds
    /// the CRDT anchor, mark and attribute; callers never send those internals.
    InsertInline {
        /// UUID of the existing text node that will contain the inline object.
        node_id: String,
        /// Exact current text returned by `read_document`.
        expected: String,
        /// UTF-8 byte boundary in `expected` at which to insert the object.
        at_utf8: usize,
        /// The semantic inline value. Document references are supported first.
        inline: InlineValue,
    },
    /// Insert one new text-shaped node as a child of an existing node.
    Insert {
        /// The new node's id: a fresh UUID, a local name (any other string)
        /// later operations in this request use for it, or absent. The
        /// server mints the UUID for a name or an absent id (`local_ids`), so
        /// past that point this is always one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node_id: Option<String>,
        /// UUID of the existing parent node. This is required: the absolute
        /// CRDT root is not a document body. For body paragraphs, use the
        /// document-title node's `node_id` from `read_document`.
        #[schemars(
            description = "Required UUID of the existing parent node. The absolute CRDT root is not a document body; for body paragraphs, use the document-title node_id returned by read_document."
        )]
        parent_id: String,
        /// UUID of an existing sibling under `parent_id`. The new node is
        /// inserted immediately after it. Omit or use null to prepend. Numeric
        /// ordinals are deliberately unsupported because concurrent edits
        /// make remote positions unstable.
        #[schemars(
            description = "Existing sibling UUID under parent_id; insert immediately after it. Omit or use null to prepend. Numeric ordinals are deliberately unsupported because concurrent edits make remote positions unstable."
        )]
        after_node_id: Option<String>,
        /// Supported document-body node kind. The JSON schema enumerates every
        /// accepted spelling so clients never have to probe with bad values.
        kind: InsertKind,
        /// Initial complete text of the new node.
        text: String,
    },
    /// Move one existing node beneath another existing node.
    Move {
        /// UUID of the node to move.
        node_id: String,
        /// Exact current text returned by `read_document`. This prevents a
        /// concurrent split from leaving the UUID alive on the wrong half and
        /// moving content other than the block the caller read.
        expected: String,
        /// UUID of the destination parent. Required; moving content to the
        /// absolute CRDT root is not a valid document edit.
        #[schemars(
            description = "Required UUID of the destination parent. Moving content to the absolute CRDT root is not a valid document edit."
        )]
        parent_id: String,
        /// UUID of an existing sibling under `parent_id`; place the moved node
        /// immediately after it. Omit or use null to make it the first child.
        #[schemars(
            description = "Existing sibling UUID under parent_id; move immediately after it. Omit or use null to make the node the first child. Numeric ordinals are unsupported."
        )]
        after_node_id: Option<String>,
    },
    /// Remove one existing non-title node and its descendants. An image has no
    /// text, so its `expected` is ignored (send an empty string).
    Remove {
        node_id: String,
        /// Exact current text returned by `read_document`.
        expected: String,
    },
    /// Set the completion state of an existing task-like node.
    SetDone {
        node_id: String,
        /// Exact current text returned by `read_document`.
        expected: String,
        done: bool,
    },
    /// Set the grammar a code block highlights as (`"rust"`, `"py"`, …).
    /// `null` restores auto-detect. The target must be a code block.
    /// `"mermaid"` makes the block a diagram, drawn from its text; a read then
    /// carries `diagram`, whether it draws (`MCP.md`, Diagrams).
    SetLanguage {
        node_id: String,
        /// Exact current text returned by `read_document`.
        expected: String,
        language: Option<String>,
    },
    /// **Not part of the published vocabulary** (`serde(skip)`): `add_image`
    /// builds this once the bytes are stored, so the image block is inserted
    /// by the same code and under the same revision rules as every other
    /// edit, and a caller never sends a hash it did not get from the store.
    #[serde(skip)]
    InsertImage {
        node_id: String,
        parent_id: String,
        after_node_id: Option<String>,
        hash: String,
        mime: String,
        width: u32,
        height: u32,
        caption: Option<String>,
    },
    /// **Not part of the published vocabulary** (`serde(skip)`): `replace_image`
    /// builds this from a verified upload. A caller cannot name a hash.
    #[serde(skip)]
    ReplaceImage {
        node_id: String,
        hash: String,
        mime: String,
        width: u32,
        height: u32,
        caption: Option<String>,
    },
    /// **Not part of the published vocabulary** (`serde(skip)`): `create_task`
    /// plants a standalone task paragraph into the workspace's hidden
    /// `task-list` document (seeding the root if needed) and marks it with
    /// `TaskReason::TasksView`.
    #[serde(skip)]
    PlantTask { node_id: String, title: String },
    /// **Not part of the published vocabulary** (`serde(skip)`): `create_task`
    /// and `update_task` pin or unpin a task on Today via the canonical
    /// `pin_to_today` / `unpin_from_today` commands.
    #[serde(skip)]
    SetToday { node_id: String, today: bool },
    /// Align a block's lines: `start`, `center` or `end`. A paragraph, a
    /// heading, a quote or an image; `expected` is the block's current text
    /// (an image has none, so it is not checked there).
    SetAlign {
        node_id: String,
        /// Exact current text returned by `read_document`.
        expected: String,
        align: AlignName,
    },
    /// Turn one inline formatting mark on or off over a byte range of an
    /// existing node's text — what Ctrl+B does to a selection. The range is
    /// UTF-8 byte offsets into `expected`, on character boundaries, and must
    /// not be empty. A read reports the result in the node's `runs`.
    SetMark {
        node_id: String,
        /// Exact current text returned by `read_document`.
        expected: String,
        start_utf8: usize,
        end_utf8: usize,
        mark: MarkName,
        on: bool,
    },
    /// This block's heading level. `heading` is 1–6, the number a read reports
    /// as `metadata.heading`; `null` returns the block to body text. A property
    /// of the whole block, so it takes no range.
    SetHeading {
        node_id: String,
        /// Exact current text returned by `read_document`.
        expected: String,
        /// 1–6, or null for body text. The range is published so the schema
        /// says it rather than `u8`'s 0–255; the server refuses outside it.
        #[schemars(range(min = 1, max = 6))]
        heading: Option<u8>,
    },
    /// A highlight colour over a byte range of an existing node's text.
    /// `highlight` is `yellow`, `green`, `blue` or `pink` — the names a read
    /// reports on `runs` — or null to clear. The same range rules as
    /// `set_mark`. The text, and any other mark on it, are untouched.
    SetHighlight {
        node_id: String,
        /// Exact current text returned by `read_document`.
        expected: String,
        start_utf8: usize,
        end_utf8: usize,
        /// `yellow`, `green`, `blue`, `pink`, or null to clear.
        highlight: Option<String>,
    },
    /// Set a callout box's look: the emoji beside its first line and the
    /// accent color of its tint. Both live on the box, so `node_id` is the node
    /// `read_document` reports as `"kind": "callout"`, never one of its lines,
    /// and `expected` is its text, which is empty.
    ///
    /// Each field stands alone: leave it out to leave it as it is, send `null`
    /// to restore the default, send a value to set it. At least one is
    /// required. `icon` is one emoji. `color` is `red`, `orange`, `yellow`,
    /// `green`, `teal`, `blue`, `purple`, `pink` or `gray` — what `read_document`
    /// reports as `metadata.colour` — and `colour` is accepted as its spelling.
    /// A target that is not a callout, a value that is not one emoji and a
    /// color that is not one of the nine are `invalid_request`, and nothing is
    /// written.
    SetCalloutLook {
        node_id: String,
        /// Exact current text returned by `read_document`: empty for a callout.
        expected: String,
        /// One emoji; `null` restores the default icon.
        #[serde(
            default,
            deserialize_with = "set_or_clear",
            skip_serializing_if = "Option::is_none"
        )]
        icon: Option<Option<String>>,
        /// An accent token; `null` restores the default tint.
        #[serde(
            default,
            alias = "colour",
            deserialize_with = "set_or_clear",
            skip_serializing_if = "Option::is_none"
        )]
        color: Option<Option<String>>,
    },
    /// Set one typed attribute on an existing node — a due date, a priority,
    /// an accent color, or a custom key this workspace defines.
    ///
    /// The value shapes are the ones `read_document` reports, so a value read
    /// from one node can be written to another unchanged. The key's definition
    /// decides what fits: `koru.due` is shared and takes a date or a zoned
    /// datetime, `koru.priority` and `koru.color` take one of their tokens, and
    /// a custom key takes whatever its definition declares. A value that does
    /// not fit is `attribute_rejected`; a key nothing defines is
    /// `unknown_attribute`. Use `add_tag` rather than setting `koru.tag` by
    /// hand — a tag is named, not spelled as a UUID.
    SetAttribute {
        node_id: String,
        /// Exact current text returned by `read_document`.
        expected: String,
        /// The attribute key — the `role` a `read_document` attribute carries.
        /// `koru.due`, `koru.priority`, `koru.color`, `koru.tag`, or a custom
        /// key this workspace has defined.
        key: String,
        value: AttributeValue,
    },
    /// Remove every value under one attribute key from an existing node.
    ///
    /// Clearing a key the node does not carry changes nothing and leaves no
    /// undo step. The key must still be one the workspace defines: a
    /// misspelling is an error, never a successful no-op.
    ClearAttribute {
        node_id: String,
        /// Exact current text returned by `read_document`.
        expected: String,
        key: String,
    },
    /// Tag an existing node, **by name**.
    ///
    /// A name is resolved case-insensitively against the workspace tag table
    /// and created when nothing answers — `fun/home` creates `fun` too, so the
    /// parent is a real tag in its own right. Supply `tag_id` instead when a
    /// `koru.tag` value read from another node is already in hand. Exactly one
    /// of the two.
    AddTag {
        node_id: String,
        /// Exact current text returned by `read_document`.
        expected: String,
        /// The tag's name; `parent/child` for a path, up to five deep.
        #[serde(default)]
        tag: Option<String>,
        /// The tag's id, as a `koru.tag` attribute value spells it.
        #[serde(default)]
        tag_id: Option<String>,
    },
    /// Untag an existing node. Exactly one of `tag` and `tag_id`, as
    /// `add_tag`.
    ///
    /// A name nothing answers to removes nothing and **creates nothing** — the
    /// tag table is not written on the way to a removal. Only the named tag
    /// goes; the node's other tags are untouched.
    RemoveTag {
        node_id: String,
        /// Exact current text returned by `read_document`.
        expected: String,
        /// The tag's name; `parent/child` for a path.
        #[serde(default)]
        tag: Option<String>,
        /// The tag's id, as a `koru.tag` attribute value spells it.
        #[serde(default)]
        tag_id: Option<String>,
    },
}

/// Which tag an operation names, once the two optional fields have been read.
///
/// **A name, not only a UUID**, because an agent reading a document sees tag
/// *ids* on nodes and has no way to invent one for a tag it wants to apply.
/// The id form is kept because it costs one branch and is the exact thing a
/// `read_document` value hands back.
enum TagSpec<'a> {
    Named(&'a str),
    Id(TagId),
}

impl<'a> TagSpec<'a> {
    fn read(
        op: &'static str,
        tag: Option<&'a String>,
        id: Option<&'a String>,
    ) -> Result<Self, ToolError> {
        match (tag, id) {
            (Some(_), Some(_)) => Err(ToolError::invalid(format!(
                "{op} takes tag or tag_id, never both"
            ))),
            (None, None) => Err(ToolError::invalid(format!(
                "{op} needs a tag name in tag, or a tag id in tag_id"
            ))),
            (Some(name), None) if koru_core::tags::fold_key(name).is_empty() => Err(
                ToolError::invalid(format!("{op} tag is empty once separators are removed")),
            ),
            (Some(name), None) => Ok(Self::Named(name.as_str())),
            (None, Some(id)) => TagId::parse(id)
                .map(Self::Id)
                .ok_or_else(|| ToolError::invalid(format!("{op} tag_id is not a UUID"))),
        }
    }
}

/// Operations meaningful while constructing a previously nonexistent body.
/// Their wire shapes match the corresponding ordinary edit variants exactly.
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
#[schemars(inline)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum InitialOperation {
    // Only the wide Bot parser constructs this variant, after validating
    // the corresponding EditOperation. The Person vocabulary is unchanged.
    #[serde(skip_deserializing)]
    #[schemars(skip)]
    BotTag {
        node_id: String,
        expected: String,
        tag: Option<String>,
        tag_id: Option<String>,
        remove: bool,
    },
    /// Insert a fresh text-shaped block. `parent_id` names the supplied
    /// document root or a node inserted earlier in this batch, by UUID or by
    /// local name; `node_id` is a UUID, a local name or absent, as the edit.
    Insert {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node_id: Option<String>,
        parent_id: String,
        /// A sibling inserted earlier in this batch; null means first.
        after_node_id: Option<String>,
        kind: InsertKind,
        text: String,
    },
    /// Insert a semantic inline object into a node inserted earlier in this
    /// batch.
    InsertInline {
        node_id: String,
        expected: String,
        at_utf8: usize,
        inline: InlineValue,
    },
    /// Set completion on a task-like node inserted earlier in this batch.
    SetDone {
        node_id: String,
        expected: String,
        done: bool,
    },
    /// Set the grammar of a code block inserted earlier in this batch.
    /// `null` restores auto-detect; `"mermaid"` makes the block a diagram.
    SetLanguage {
        node_id: String,
        expected: String,
        language: Option<String>,
    },
    /// Align a block inserted earlier in this batch, exactly as the edit of
    /// the same name.
    SetAlign {
        node_id: String,
        expected: String,
        align: AlignName,
    },
    /// Format a byte range of a node inserted earlier in this batch, exactly
    /// as the edit of the same name.
    SetMark {
        node_id: String,
        expected: String,
        start_utf8: usize,
        end_utf8: usize,
        mark: MarkName,
        on: bool,
    },
    /// Set the look of a callout inserted earlier in this batch, exactly as
    /// the edit operation of the same name does.
    SetCalloutLook {
        node_id: String,
        expected: String,
        #[serde(
            default,
            deserialize_with = "set_or_clear",
            skip_serializing_if = "Option::is_none"
        )]
        icon: Option<Option<String>>,
        #[serde(
            default,
            alias = "colour",
            deserialize_with = "set_or_clear",
            skip_serializing_if = "Option::is_none"
        )]
        color: Option<Option<String>>,
    },
}

/// How a block's lines sit in their column, by the names a read reports.
/// `start` is the default and is stored as no value at all.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
enum AlignName {
    Start,
    Center,
    End,
}

impl AlignName {
    fn to_core(self) -> Option<koru_core::node::Align> {
        match self {
            Self::Start => None,
            Self::Center => Some(koru_core::node::Align::Center),
            Self::End => Some(koru_core::node::Align::End),
        }
    }
}

/// The inline formatting marks a run can carry, each independent of the
/// others; the names a read reports them under.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
enum MarkName {
    Bold,
    Italic,
    Underline,
    Strike,
    Code,
}

impl From<MarkName> for koru_core::Mark {
    fn from(mark: MarkName) -> Self {
        match mark {
            MarkName::Bold => Self::Bold,
            MarkName::Italic => Self::Italic,
            MarkName::Underline => Self::Underline,
            MarkName::Strike => Self::Strike,
            MarkName::Code => Self::Code,
        }
    }
}

/// The byte range a `set_mark` or `set_highlight` names, checked against the
/// text it was read from: inside it, on character boundaries, and not empty —
/// an empty range would write nothing, and a no-op that answers success is
/// how a misspelt offset goes unnoticed.
fn mark_range(
    op: &str,
    expected: &str,
    start_utf8: usize,
    end_utf8: usize,
) -> Result<std::ops::Range<usize>, ToolError> {
    if start_utf8 >= end_utf8 {
        return Err(ToolError::invalid(format!(
            "{op} range is empty: end_utf8 must be greater than start_utf8"
        )));
    }
    if end_utf8 > expected.len()
        || !expected.is_char_boundary(start_utf8)
        || !expected.is_char_boundary(end_utf8)
    {
        return Err(ToolError::invalid(format!(
            "{op} range {start_utf8}..{end_utf8} is outside expected or splits a character (expected is {} bytes)",
            expected.len()
        )));
    }
    Ok(start_utf8..end_utf8)
}

/// Highlight colours the theme can draw. An unknown name would still paint,
/// as the first swatch, so a misspelling must be refused here rather than stored.
const HIGHLIGHT_COLOURS: [&str; 4] = ["yellow", "green", "blue", "pink"];

fn highlight_colour(highlight: Option<&str>) -> Result<Option<&str>, ToolError> {
    match highlight {
        None => Ok(None),
        Some(name) => HIGHLIGHT_COLOURS
            .iter()
            .copied()
            .find(|colour| *colour == name)
            .map(Some)
            .ok_or_else(|| {
                ToolError::invalid(
                    "set_highlight highlight must be yellow, green, blue, pink, or null to clear",
                )
            }),
    }
}

fn heading_level(heading: Option<u8>) -> Result<Option<Heading>, ToolError> {
    match heading {
        None => Ok(None),
        Some(level @ 1..=6) => Ok(Heading::from_level(i64::from(level))),
        Some(level) => Err(ToolError::invalid(format!(
            "set_heading heading must be 1–6, or null for body text; {level} is not"
        ))),
    }
}

#[derive(Debug, Copy, Clone, Serialize, Deserialize, schemars::JsonSchema)]
#[schemars(inline)]
#[serde(rename_all = "snake_case")]
enum InsertKind {
    Task,
    Paragraph,
    Quote,
    #[serde(rename = "listblock")]
    ListBlock,
    Table,
    Code,
    Divider,
    // No `contact`: a contact is a root-level reference node the `@` pill
    // creates, not a body block, and inserting one into a body did not
    // survive a read (ADR-471). It returns when contacts are a supported
    // surface, with the pill's find-or-create semantics rather than a bare
    // insert.
    //
    // A callout box: a container with no text of its own. The inserted node
    // is the box; a non-empty `text` becomes a first paragraph inside it,
    // and later inserts under it are the rest of the box's lines. It
    // arrives with the default icon and tint; `set_callout_look` changes them.
    // A plain comment, not `///`: schemars publishes a documented variant as
    // a branch of its own, which split `kind` into two schemas.
    Callout,
}

impl From<InsertKind> for Kind {
    fn from(value: InsertKind) -> Self {
        match value {
            InsertKind::Task => Self::Task,
            InsertKind::Paragraph => Self::Paragraph,
            InsertKind::Quote => Self::Quote,
            InsertKind::ListBlock => Self::ListBlock,
            InsertKind::Table => Self::Table,
            InsertKind::Code => Self::Code,
            InsertKind::Divider => Self::Divider,
            InsertKind::Callout => Self::Callout,
        }
    }
}

/// What an operation needs that the content document does not hold, resolved
/// once by the adapter before anything is applied.
///
/// Documents and files come from the manifest; tags and custom attribute
/// definitions come from the workspace system document. All of it is read
/// before the validation fork, because `apply_ops` runs twice — once against a
/// fork to validate, once for real — and a resolution that ran inside it would
/// run twice too.
///
/// `attrs` is therefore the one field that can be *replaced* between the two
/// passes: the validation pass sees ids minted on a fork of the system
/// document, and once the batch has been proved [`PendingAttrs::commit`]
/// answers the ids that were actually persisted (Q41).
struct InlineContext {
    profile: CoreProfileId,
    workspace: CoreWorkspaceId,
    documents: HashMap<StoreDocumentId, String>,
    files: HashMap<StoreDocumentId, String>,
    attrs: AttrContext,
}

/// The workspace system document's answers to this batch's questions.
///
/// Empty is the ordinary state: a batch that names no tag and no custom key
/// never opens the system document at all, which is what keeps an ordinary
/// text edit one store round trip.
#[derive(Default, Debug)]
struct AttrContext {
    /// Tag fold key → the record it names. A name absent here named no live
    /// tag, which is a no-op for `remove_tag` and cannot happen for `add_tag`
    /// (which creates).
    tags: HashMap<String, TagId>,
    /// Custom attribute key → its definition. System keys are not in here:
    /// their definitions are this build's, in code.
    definitions: HashMap<String, AttributeDefinition>,
}

impl AttrContext {
    /// The definition behind `key` — the system registry first, because its
    /// semantics are never the workspace's to override.
    fn definition(&self, key: &str) -> Option<AttributeDefinition> {
        koru_core::attributes::system_definition(key).or_else(|| self.definitions.get(key).cloned())
    }

    fn unknown(key: &str) -> ToolError {
        ToolError::from(koru_core::StoreError::UnknownAttribute(key.to_owned()))
    }

    /// The id behind a `TagSpec`. `None` only for a name nothing answers to,
    /// which is a `remove_tag` of a tag that was never there.
    fn tag(&self, spec: &TagSpec<'_>) -> Option<TagId> {
        match spec {
            TagSpec::Id(id) => Some(*id),
            TagSpec::Named(name) => self.tags.get(&koru_core::tags::fold_key(name)).copied(),
        }
    }
}

/// A store session left on the way out, however the way out is reached.
///
/// The system document's session used to be opened and left inside one
/// function; it now spans the validation of a whole batch, so the leave can no
/// longer sit at the end of a body. A guard is what keeps it from being missed
/// on an error path in the middle.
struct SessionGuard(DocumentSession);

impl Drop for SessionGuard {
    fn drop(&mut self) {
        self.0.leave();
    }
}

/// What one batch still owes the workspace system document, held until the
/// batch is known good.
///
/// **This is the whole of the Q41 fix.** Tag names have to be resolved before
/// validation, because validation needs the ids; they do not have to be
/// *created* before it. Resolution happens twice — once on a fork whose ids go
/// nowhere, once here — and only the second one reaches a table anybody else
/// can see. A batch refused in between drops this value, and dropping it
/// writes nothing.
enum PendingAttrs<'a> {
    /// Nothing to write: the batch asked the table nothing, or every name it
    /// asked about already had a record. The context handed back beside this
    /// is final.
    Settled,
    /// The workspace has a system document, open and untouched.
    Held {
        system: SystemSession,
        asked: AttrRequests<'a>,
    },
    /// The workspace has no system document and this batch needs one.
    /// Registering one is a manifest write, so it waits with the tags.
    Absent {
        workspace: StoreWorkspaceId,
        asked: AttrRequests<'a>,
    },
}

impl PendingAttrs<'_> {
    /// Whether committing this may write — the `system` effect an edit
    /// plans before its `document` one.
    fn writes(&self) -> bool {
        !matches!(self, Self::Settled)
    }

    /// The system document it would write, when the workspace has one.
    fn document(&self) -> Option<StoreDocumentId> {
        match self {
            Self::Held { system, .. } => Some(system.id),
            _ => None,
        }
    }

    /// Write what the batch asked for, now that the batch has been proved.
    ///
    /// Answers the context the *real* pass must use, because the ids in it are
    /// the ids that were persisted rather than the fork's — `None` when the
    /// context from [`LocalBackend::attr_context`] was already final — and the
    /// system document it wrote, `None` when it wrote nothing.
    ///
    /// It resolves rather than replaying the fork's ids deliberately:
    /// `create_tag` reuses on a fold-key match, so a tag some other peer
    /// created while this batch was being checked is *answered* here instead
    /// of duplicated.
    fn commit(
        &mut self,
        backend: &LocalBackend,
        message: Option<&str>,
    ) -> Result<(Option<AttrContext>, Option<StoreDocumentId>), ToolError> {
        let (mut system, asked, registered) = match std::mem::replace(self, Self::Settled) {
            Self::Settled => return Ok((None, None)),
            Self::Held { system, asked } => (system, asked, false),
            Self::Absent { workspace, asked } => {
                let system = backend
                    .system_document(workspace, true, message)?
                    .ok_or_else(|| {
                        ToolError::invalid("the workspace system document is missing")
                    })?;
                (system, asked, true)
            }
        };
        let (context, created) = asked.resolve(&mut system.doc, koru_workspace::open::now_ms())?;
        // A table registered for this batch is written with what the batch
        // added to it, in one persist.
        let written = created || registered;
        if written {
            backend.persist(&mut system.session.0, &mut system.doc)?;
        }
        Ok((Some(context), written.then_some(system.id)))
    }
}

/// What one batch asks of the workspace system document — read from the
/// operations before the document is opened, so a batch that asks nothing
/// never opens one.
///
/// Split out from [`LocalBackend::attr_context`] so the two decisions that
/// matter — *what does this batch need* and *what does the table answer* —
/// are testable against an in-memory [`SystemDoc`], with no store anywhere
/// near them.
#[derive(Default, Debug, PartialEq)]
struct AttrRequests<'a> {
    /// Named tags, in first-seen order, each paired with whether some
    /// operation needs it to exist afterwards. Folded by tag fold key, so a
    /// batch naming `#Home` and `#home` asks once.
    tags: Vec<(&'a str, bool)>,
    /// Keys the system registry does not answer — the workspace's own.
    keys: Vec<&'a str>,
}

impl<'a> AttrRequests<'a> {
    fn read(operations: &'a [EditOperation]) -> Result<Self, ToolError> {
        let mut asked = Self::default();
        for operation in operations {
            let (op, tag, tag_id, create) = match operation {
                EditOperation::AddTag { tag, tag_id, .. } => ("add_tag", tag, tag_id, true),
                EditOperation::RemoveTag { tag, tag_id, .. } => ("remove_tag", tag, tag_id, false),
                EditOperation::SetAttribute { key, .. }
                | EditOperation::ClearAttribute { key, .. } => {
                    if koru_core::attributes::system_definition(key).is_none()
                        && !asked.keys.contains(&key.as_str())
                    {
                        asked.keys.push(key);
                    }
                    continue;
                }
                _ => continue,
            };
            // Read here as well as in `apply_ops` so a malformed pair is
            // refused before anything is created rather than after.
            if let TagSpec::Named(name) = TagSpec::read(op, tag.as_ref(), tag_id.as_ref())? {
                let fold = koru_core::tags::fold_key(name);
                match asked
                    .tags
                    .iter_mut()
                    .find(|(held, _)| koru_core::tags::fold_key(held) == fold)
                {
                    Some(entry) => entry.1 |= create,
                    None => asked.tags.push((name, create)),
                }
            }
        }
        Ok(asked)
    }

    fn is_empty(&self) -> bool {
        self.tags.is_empty() && self.keys.is_empty()
    }

    fn creates(&self) -> bool {
        self.tags.iter().any(|(_, create)| *create)
    }

    /// Ask a **copy** of the table, so a batch that is only being checked
    /// creates nothing.
    ///
    /// Every answer for a tag that already exists is the real one:
    /// `create_tag` reuses on a fold-key match, and a fork of an
    /// already-folded document folds to itself. An id minted here belongs to
    /// the fork and is thrown away with it — [`Self::resolve`] against the
    /// document the workspace can see is what mints the one that gets stored,
    /// and [`PendingAttrs::commit`] is the only caller of that.
    fn resolve_on_fork(
        &self,
        system: &SystemDoc,
        now_ms: i64,
    ) -> Result<(AttrContext, bool), ToolError> {
        let mut fork = SystemDoc::from_snapshot(&system.export_snapshot()?)?;
        self.resolve(&mut fork, now_ms)
    }

    /// Ask the table. Answers the context and whether anything was written to
    /// the system document — a `false` there is what keeps a batch of pure
    /// lookups from publishing an empty update.
    ///
    /// **This writes**, so on the batch path it is reached only through
    /// [`PendingAttrs::commit`], after validation.
    fn resolve(
        &self,
        system: &mut SystemDoc,
        now_ms: i64,
    ) -> Result<(AttrContext, bool), ToolError> {
        let mut context = AttrContext::default();
        let mut created = false;
        for (name, create) in &self.tags {
            let fold = koru_core::tags::fold_key(name);
            if *create {
                // `create_tag` *is* the lookup: a matching fold key answers the
                // existing record and writes nothing, so reuse and creation are
                // one call and cannot disagree (ADR-185). It also creates the
                // parent records a `/`-path implies.
                let before = system.tags().len();
                let id = system.create_tag(name, None, now_ms)?;
                created |= system.tags().len() != before;
                context.tags.insert(fold, id);
            } else if let Some(entry) = system
                .tags()
                .into_iter()
                .find(|entry| entry.fold_key() == fold)
            {
                context.tags.insert(fold, entry.id);
            }
        }
        for definition in system.definitions() {
            if self.keys.contains(&definition.key.as_str()) {
                context
                    .definitions
                    .insert(definition.key.clone(), definition);
            }
        }
        match self
            .keys
            .iter()
            .find(|key| !context.definitions.contains_key(**key))
        {
            Some(key) => Err(AttrContext::unknown(key)),
            None => Ok((context, created)),
        }
    }
}

impl InlineContext {
    fn routed_document_attr(&self, document: StoreDocumentId, label: &str) -> Attr {
        self.document_reference_attr(document, None, label)
    }

    fn document_reference_attr(
        &self,
        document: StoreDocumentId,
        node: Option<NodeId>,
        label: &str,
    ) -> Attr {
        let core_id = CoreDocumentId::from_uuid(document.as_uuid());
        Attr::labelled(
            "document",
            AttrValue::Document(DocumentReference {
                document: core_id,
                node,
            }),
            label,
        )
    }

    fn document_attr(
        &self,
        document_id: &str,
        node_id: Option<&str>,
        label: Option<&str>,
    ) -> Result<Attr, ToolError> {
        let store_id = document(document_id)?;
        let title = self
            .documents
            .get(&store_id)
            .ok_or_else(|| ToolError::invalid("inline document_id is not in this workspace"))?;
        // Shape is checked even though membership is not: a node id that is not
        // a uuid names nothing at all, and refusing it here is cheaper than a
        // pill that can never resolve.
        let node = node_id
            .map(|raw| {
                NodeId::parse(raw).ok_or_else(|| ToolError::invalid("inline node_id is not a uuid"))
            })
            .transpose()?;
        Ok(self.document_reference_attr(store_id, node, label.unwrap_or(title)))
    }

    fn attachment_attr(&self, file_id: &str, label: Option<&str>) -> Result<Attr, ToolError> {
        let store_id = document(file_id)?;
        let title = self
            .files
            .get(&store_id)
            .ok_or_else(|| ToolError::invalid("inline file_id is not in this workspace"))?;
        let core_id = CoreDocumentId::from_uuid(store_id.as_uuid());
        Ok(Attr::labelled(
            "attachment",
            AttrValue::Ref(Ref::in_doc(
                NodeId::from_uuid(store_id.as_uuid()),
                DocRef::DocumentAt {
                    profile: self.profile,
                    workspace: self.workspace,
                    document: core_id,
                },
            )),
            label.unwrap_or(title),
        ))
    }
}

/// Apply one batch, and answer what task activity it produced.
///
/// The returned [`tasks::Wrapper`] is the batch's accumulated attribution —
/// **MCP's burst is the call** — and it is delivered by the caller *after* the
/// durability wait, never here: an activity line that described bytes the Store
/// had not acknowledged would be a second answer to "did this happen"
/// ([ADR-286]).
///
/// [ADR-286]: ../../../docs/decisions/ADR-276-300.md#adr-286-taskboundary--six-canonical-commands-own-task-state-and-every-host-is-a-thin-wrapper-around-them
/// The node's `koru.priority`, or `None` when it has none — or when the node
/// cannot be read at all, which is the same answer for this purpose: an event
/// is owed only when a value *moved*, and a value nobody can read did not.
fn priority_of(doc: &WorkspaceDoc, id: NodeId) -> Option<koru_core::attributes::Priority> {
    doc.read(id).ok().and_then(|node| node.priority())
}

/// **`task.priority.changed` at the priority door**, when the target is already
/// a task ([ADR-286]'s table, T-0).
///
/// The desktop's identical half is `set_attribute_routed`'s `PriorityOnTask`
/// arm in `koru-editor`; the two read the same before-value, compare it to the
/// same after-value and mint the same three-token `change`, which is what makes
/// this a golden-case comparison rather than a code review.
///
/// Nothing is emitted when the value did not move: the attribute doors are
/// guarded, so re-asserting a priority writes no op, and an event for a write
/// that did not happen is a lie about the document.
///
/// [ADR-286]: ../../../docs/decisions/ADR-276-300.md#adr-286-taskboundary--six-canonical-commands-own-task-state-and-every-host-is-a-thin-wrapper-around-them
fn note_priority_changed(
    wrapper: &mut tasks::Wrapper,
    doc: &WorkspaceDoc,
    id: NodeId,
    before: Option<koru_core::attributes::Priority>,
) {
    let after = priority_of(doc, id);
    if before == after {
        return;
    }
    // A document with no workspace identity cannot be addressed as a task, and
    // a reference missing its first segment is not one — the same read every
    // command's own preflight makes first.
    let Some(task) = koru_core::tasks::refs::task_ref(doc, id) else {
        return;
    };
    wrapper.note_intent(koru_core::tasks::ActivityIntent::PriorityChanged {
        task,
        change: match (before, after) {
            (_, None) => koru_core::tasks::AttrChange::Cleared,
            (None, Some(_)) => koru_core::tasks::AttrChange::Set,
            (Some(_), Some(_)) => koru_core::tasks::AttrChange::Changed,
        },
        priority: after,
    });
}

fn apply_ops(
    doc: &mut WorkspaceDoc,
    operations: &[EditOperation],
    inline_context: &InlineContext,
) -> Result<tasks::Wrapper, ToolError> {
    let mut wrapper = tasks::Wrapper::new();
    for operation in operations {
        match operation {
            EditOperation::ReplaceText {
                node_id,
                expected,
                text,
            } => {
                let id = node(node_id)?;
                if doc.read(id)?.content.as_text() != Some(expected.as_str()) {
                    return Err(ToolError {
                        code: "precondition_failed".into(),
                        message: "replace_text expected value does not match".into(),
                        details: None,
                    });
                }
                doc.set_text(id, text)?;
                // **A task's own text moved** (ADR-273, T-0). Asked only when
                // the text actually differs: re-asserting the value a node
                // already has writes no op, and an event saying somebody was
                // editing when nobody was is worse than none. The wrapper
                // dedupes, so a batch that rewrites one task forty times is
                // still one event — MCP's burst is the call.
                if text != expected {
                    wrapper.note_content_changed(doc, id)?;
                }
            }
            EditOperation::InsertInline {
                node_id,
                expected,
                at_utf8,
                inline,
            } => {
                let id = node(node_id)?;
                let Some(current) = doc.read(id)?.content.as_text().map(str::to_owned) else {
                    return Err(ToolError::invalid(
                        "insert_inline target is not a text-shaped node",
                    ));
                };
                if current != *expected {
                    return Err(ToolError {
                        code: "precondition_failed".into(),
                        message: "insert_inline expected value does not match".into(),
                        details: None,
                    });
                }
                if *at_utf8 > current.len() || !current.is_char_boundary(*at_utf8) {
                    return Err(ToolError::invalid(
                        "at_utf8 must be a UTF-8 byte boundary within expected",
                    ));
                }
                let attr = match inline {
                    InlineValue::Document {
                        document_id,
                        node_id,
                        label,
                    } => inline_context.document_attr(
                        document_id,
                        node_id.as_deref(),
                        label.as_deref(),
                    )?,
                    InlineValue::Attachment { file_id, label } => {
                        inline_context.attachment_attr(file_id, label.as_deref())?
                    }
                    InlineValue::Link { url, label } => link_attr(url, label.as_deref())?,
                };
                doc.insert_pill(id, *at_utf8, &attr)?;
                // A pill is an anchor character in the row's text, so this is
                // that row's own text changing — the same note the
                // `replace_text` arm makes, and unconditional because an insert
                // always changes something.
                wrapper.note_content_changed(doc, id)?;
            }
            EditOperation::Insert {
                node_id,
                parent_id,
                after_node_id,
                kind,
                text,
            } => {
                let kind = Kind::from(*kind);
                // A callout is a container with no text of its own: its lines
                // are its children (MCP.md, "A callout is a box"). One `insert`
                // still makes a one-line callout — the box, and when `text` is
                // non-empty, a first paragraph inside it — so `node_id` names
                // the box, which is what the caller asked for and what later
                // inserts use as `parent_id`.
                let (mut value, first_line) = if kind == Kind::Callout {
                    let line = (!text.is_empty())
                        .then(|| Node::paragraph(text.as_str()))
                        .transpose()?;
                    (Node::callout(None, None)?, line)
                } else {
                    (Node::new(kind, Content::text(text))?, None)
                };
                // `local_ids` has minted an id for one left out before any
                // operation runs, so an absent one here is a caller that
                // skipped it, refused as no UUID.
                value.id = node(node_id.as_deref().unwrap_or_default())?;
                let parent = parent(parent_id)?;
                let index = after_index(doc, parent, after_node_id.as_deref())?;
                let id = doc.insert(parent, value)?;
                doc.move_node(id, parent, index)?;
                if let Some(line) = first_line {
                    doc.insert(Parent::Node(id), line)?;
                }
                // **And what it was created in** (D-2c, SPEC §5(d), ADR-272).
                // D-2b wired the arrival half of `Move` and parked this arm as
                // "a separate question nobody has asked yet"; the answer is the
                // same one, told as a creation rather than a move. An agent
                // inserting an unchecked item into a completed task's checklist
                // reopens it, reason `UNFINISHED_CHILD_ADDED`, exactly as
                // pressing Enter there does — SPEC §2's same-commands
                // invariant, and the sort of gap that is invisible until the
                // two surfaces are compared.
                //
                // `reclassify` rather than `reclassify_moved`: nothing moved, so
                // this is `task.child.added`. There is no departure half — a
                // node that has just been created was nowhere before. Asked
                // after the insert has landed and only when it did, since a
                // refused `insert` or `move_node` leaves this arm by `?`.
                wrapper.run_optional(doc, |ws| koru_core::tasks::reclassify(ws, id))?;
            }
            EditOperation::Move {
                node_id,
                expected,
                parent_id,
                after_node_id,
            } => {
                let id = node(node_id)?;
                validate_expected_if_text(doc, id, expected, "move")?;
                if doc.parent(id)? == Parent::Root && doc.read(id)?.kind == Kind::Document {
                    return Err(ToolError::invalid(
                        "the document title root cannot be moved",
                    ));
                }
                let parent = parent(parent_id)?;
                let index = move_after_index(doc, id, parent, after_node_id.as_deref())?;
                // **What this node would leave, asked before it moves** (T-0c,
                // ADR-273's `task.child.removed`). It is the one task question
                // a move cannot answer afterwards: the ancestry that answers it
                // is exactly what the move takes away. A move within one task —
                // a reorder, a nesting deeper inside it — answers `None` below
                // and owes nothing.
                let departing = koru_core::tasks::departing(doc, id)?;
                doc.move_node(id, parent, index)?;
                // **And what it arrived in** (D-2b, SPEC §5, ADR-272). A move
                // is a structural user command wherever it comes from, so
                // putting unfinished work under a completed task reopens it,
                // reason `UNFINISHED_CHILD_ADDED` — the same answer the
                // desktop's drag gets from the same function, which is the
                // whole of SPEC §2's same-commands invariant. Told as a *move*
                // (`task.child.moved`), because the classification cannot know
                // which gesture produced it and guessing would file half the
                // feed under the wrong event.
                //
                // Asked **after** the move has landed — the ancestry a node
                // arrived in is still there to read, which is exactly why the
                // departure above had to be asked before it — and only when the
                // move actually happened, since a refused `move_node` leaves
                // this arm by `?`. `reclassify_moved` answers `None` for every
                // ordinary reorder, so nothing above a document with no
                // completed task costs more than one classification.
                //
                // Through `run_optional` rather than `note_intent`: this is a
                // command, so its intents inherit the causation id the outcome
                // minted, and MCP keeps a chain root per op (ADR-273).
                wrapper.run_optional(doc, |ws| koru_core::tasks::reclassify_moved(ws, id))?;
                if let Some(departing) = departing
                    && let Some(intent) = departing.moved(doc)?
                {
                    wrapper.note_intent(intent);
                }
            }
            EditOperation::Remove { node_id, expected } => {
                let id = node(node_id)?;
                validate_expected_if_text(doc, id, expected, "remove")?;
                if doc.parent(id)? == Parent::Root && doc.read(id)?.kind == Kind::Document {
                    return Err(ToolError::invalid(
                        "the document title root cannot be removed",
                    ));
                }
                // The same question, spent the other way: a delete is
                // unconditional, because there is no chain left to re-read.
                // Asked before the node goes, and only about the node named —
                // its subtree loses a task ancestor that is going with it, and
                // an event filed under a task that no longer exists is noise.
                let departing = koru_core::tasks::departing(doc, id)?;
                doc.delete(id)?;
                if let Some(departing) = departing {
                    wrapper.note_intent(departing.deleted());
                }
            }
            EditOperation::SetDone {
                node_id,
                expected,
                done,
            } => {
                let id = node(node_id)?;
                // An image task has no text to compare. The node id is the target.
                validate_expected_if_text(doc, id, expected, "set_done")?;
                // **On a task, `set_done` means the lifecycle** (ADR-272's
                // reconciliation table, row 9). The desktop's checkbox asks
                // `tasks::checkbox_completes`, because a rich task's box is a
                // distinct gesture SPEC §5 gives a smaller meaning to; MCP has
                // no box, only an operation named `set_done`, whose only
                // sensible reading on a task is completion — so it asks
                // `is_task_node` and runs the command whenever the target is
                // one, children or not. Both surfaces run the same command
                // whenever they mean completion, which is what the correctness
                // invariant asks (SPEC §2).
                //
                // Row 10 is the other half: on a plain checklist item this is
                // the ordinary checkbox door, which never creates a task and
                // never touches a lifecycle.
                if koru_core::tasks::is_task_node(doc, id)? {
                    let reason = if *done {
                        koru_core::tasks::LifecycleReason::ExplicitComplete
                    } else {
                        koru_core::tasks::LifecycleReason::ExplicitReopen
                    };
                    let done = *done;
                    wrapper.run(doc, |ws| {
                        if done {
                            koru_core::tasks::complete_task(
                                ws,
                                id,
                                reason,
                                koru_core::time::DateOnly::new(chrono::Local::now().date_naive()),
                            )
                        } else {
                            koru_core::tasks::reopen_task(ws, id, reason)
                        }
                    })?;
                } else {
                    // `set_checkbox` rather than the raw `set_done` it used to
                    // call: a guarded no-op inside one atomic group, so an
                    // agent re-asserting a value leaves no phantom undo step
                    // for the person at the keyboard.
                    doc.set_checkbox(id, *done)?;
                }
            }
            EditOperation::SetLanguage {
                node_id,
                expected,
                language,
            } => {
                let id = node(node_id)?;
                validate_expected_text(doc, id, expected, "set_language")?;
                if doc.read(id)?.kind != Kind::Code {
                    return Err(ToolError::invalid(
                        "set_language target must be a code block",
                    ));
                }
                doc.set_language(id, language.as_deref())?;
            }
            EditOperation::InsertImage {
                node_id,
                parent_id,
                after_node_id,
                hash,
                mime,
                width,
                height,
                caption,
            } => {
                image_upload::write_insert(
                    doc,
                    node_id,
                    parent_id,
                    after_node_id.as_deref(),
                    &image_upload::VerifiedImage {
                        upload_id: String::new(),
                        hash: hash.clone(),
                        mime: mime.clone(),
                        width: *width,
                        height: *height,
                        size: 0,
                        filename: None,
                        expires_at_ms: 0,
                    },
                    caption.as_deref(),
                )?;
            }
            EditOperation::ReplaceImage {
                node_id,
                hash,
                mime,
                width,
                height,
                caption,
            } => {
                image_upload::write_replace(
                    doc,
                    node_id,
                    &image_upload::VerifiedImage {
                        upload_id: String::new(),
                        hash: hash.clone(),
                        mime: mime.clone(),
                        width: *width,
                        height: *height,
                        size: 0,
                        filename: None,
                        expires_at_ms: 0,
                    },
                    caption.as_deref(),
                )?;
            }
            EditOperation::PlantTask { node_id, title } => {
                let id = node(node_id)?;
                let root = match koru_workspace::document_root(doc) {
                    Some(root) => root,
                    None => {
                        let root = doc.insert(
                            Parent::Root,
                            Node::document(koru_workspace::tasks::TASK_LIST_TITLE)?,
                        )?;
                        doc.insert(Parent::Node(root), Node::paragraph("")?)?;
                        doc.stamp_schema_version()?;
                        root
                    }
                };
                let mut value = Node::paragraph(title)?;
                value.id = id;
                doc.insert(Parent::Node(root), value)?;
                wrapper.run(doc, |ws| {
                    koru_core::tasks::ensure_task(
                        ws,
                        id,
                        koru_core::attributes::TaskReason::TasksView,
                    )
                })?;
            }
            EditOperation::SetToday { node_id, today } => {
                let id = node(node_id)?;
                let pin = *today;
                wrapper.run(doc, |ws| {
                    if pin {
                        koru_core::tasks::pin_to_today(ws, id)
                    } else {
                        koru_core::tasks::unpin_from_today(ws, id)
                    }
                })?;
            }
            EditOperation::SetAlign {
                node_id,
                expected,
                align,
            } => {
                let id = node(node_id)?;
                // An image holds a blob, not text, so there is nothing to
                // compare; every other block carries the usual precondition.
                validate_expected_if_text(doc, id, expected, "set_align")?;
                doc.set_align(id, align.to_core())?;
            }
            EditOperation::SetMark {
                node_id,
                expected,
                start_utf8,
                end_utf8,
                mark,
                on,
            } => {
                let id = node(node_id)?;
                validate_expected_text(doc, id, expected, "set_mark")?;
                let range = mark_range("set_mark", expected, *start_utf8, *end_utf8)?;
                doc.set_mark(id, range, (*mark).into(), *on)?;
            }
            EditOperation::SetHeading {
                node_id,
                expected,
                heading,
            } => {
                let id = node(node_id)?;
                validate_expected_text(doc, id, expected, "set_heading")?;
                let level = heading_level(*heading)?;
                doc.set_heading(id, level)?;
            }
            EditOperation::SetHighlight {
                node_id,
                expected,
                start_utf8,
                end_utf8,
                highlight,
            } => {
                let id = node(node_id)?;
                validate_expected_text(doc, id, expected, "set_highlight")?;
                let range = mark_range("set_highlight", expected, *start_utf8, *end_utf8)?;
                let colour = highlight_colour(highlight.as_deref())?;
                doc.set_highlight(id, range, colour)?;
            }
            EditOperation::SetCalloutLook {
                node_id,
                expected,
                icon,
                color,
            } => {
                let id = node(node_id)?;
                validate_expected_text(doc, id, expected, "set_callout_look")?;
                let current = doc.read(id)?;
                if current.kind != Kind::Callout {
                    return Err(ToolError::invalid(
                        "set_callout_look target must be a callout, the box read_document reports as kind callout",
                    ));
                }
                if icon.is_none() && color.is_none() {
                    return Err(ToolError::invalid(
                        "set_callout_look needs icon, color or both; null restores the default",
                    ));
                }
                // Both values are read before either is written, so a color
                // that is not one of the nine cannot leave the icon changed.
                let icon = icon
                    .as_ref()
                    .map(|icon| callout_icon(icon.as_deref()))
                    .transpose()?;
                let color = color
                    .as_ref()
                    .map(|color| callout_color(color.as_deref()))
                    .transpose()?;
                // A guarded write, like `set_checkbox`: an agent re-asserting
                // the look a box already has leaves no phantom undo step for
                // the person at the keyboard.
                if let Some(icon) = icon
                    && icon != current.meta.icon.as_deref()
                {
                    doc.set_icon(id, icon)?;
                }
                if let Some(color) = color
                    && color != current.meta.colour.as_deref()
                {
                    doc.set_color(id, color)?;
                }
            }
            EditOperation::SetAttribute {
                node_id,
                expected,
                key,
                value,
            } => {
                let id = node(node_id)?;
                validate_expected_if_text(doc, id, expected, "set_attribute")?;
                // **The model validates, not this layer.** `set_attribute`
                // and `set_attribute_defined` run the definition's own check
                // — which is where the rule that the three temporal shapes do
                // not substitute for one another actually lives. Re-checking
                // shapes here would be a second authority on the same
                // question, and the two would drift.
                let value = value.to_core()?;
                // The definition is resolved **first**, so a key nothing
                // defines stays a misspelling whatever the routing would have
                // said about it.
                let custom = match koru_core::attributes::system_definition(key) {
                    Some(_) => None,
                    None => Some(
                        inline_context
                            .attrs
                            .definitions
                            .get(key)
                            .ok_or_else(|| AttrContext::unknown(key))?,
                    ),
                };
                // ADR-273's one routing rule, asked in the model rather than
                // restated here. `Refused` — the two command-only keys — falls
                // through to the ordinary door on purpose: that door answers
                // `attribute_rejected` in the model's own words, and refusing
                // again here would be a second authority on one question.
                // Excluded kinds are refused by `route_attribute` itself, as
                // `task_rejected` with `kind_not_capable`.
                let route = koru_core::tasks::route_attribute(doc, id, key)?;
                if matches!(route, koru_core::tasks::AttributeRoute::Due) {
                    // A due creates a task. That is available on a text block.
                    // An image or a file that is not already a task stays one
                    // the editor makes; re-dating one that is a task is allowed.
                    if doc.read(id)?.content.as_text().is_none()
                        && !koru_core::tasks::is_task_node(doc, id)?
                    {
                        return Err(ToolError::invalid(
                            "an image or a file cannot be made a task from here yet",
                        ));
                    }
                    // The wire contract is unchanged — this is still
                    // `set_attribute` with `koru.due` — and the routing is
                    // internal: a due *is* a task, so the command writes the
                    // marker in the same atomic group and answers one outcome.
                    let due = due_value(key, value)?;
                    wrapper.run(doc, |ws| koru_core::tasks::set_due(ws, id, due))?;
                } else {
                    // **The priority door** (ADR-273's table: *only when the
                    // target already `is_task`*), which is what
                    // `PriorityOnTask` names. Nothing is routed anywhere — the
                    // write below is the ordinary attribute door, unchanged —
                    // and the only difference is that a task owes an event
                    // afterwards. Priority on a plain node owes nothing, which
                    // is why the route is asked rather than the key.
                    let on_task = matches!(route, koru_core::tasks::AttributeRoute::PriorityOnTask);
                    let before = on_task.then(|| priority_of(doc, id)).flatten();
                    if let Some(def) = custom {
                        doc.set_attribute_defined(id, def, value)?;
                    } else {
                        doc.set_attribute(id, key, value)?;
                    }
                    if on_task {
                        note_priority_changed(&mut wrapper, doc, id, before);
                    }
                }
            }
            EditOperation::ClearAttribute {
                node_id,
                expected,
                key,
            } => {
                let id = node(node_id)?;
                validate_expected_if_text(doc, id, expected, "clear_attribute")?;
                // Refused rather than shrugged at: a clear of a key nothing
                // defines is a misspelling, and answering it with the same
                // silence a genuinely absent value gets would hide it.
                if inline_context.attrs.definition(key).is_none() {
                    return Err(AttrContext::unknown(key));
                }
                // The same routing rule, and the same reasons — see the
                // `set_attribute` arm above. `clear_due` **marks first**,
                // inside one atomic group, so taking a deadline away never
                // takes the task with it (SPEC §3).
                let route = koru_core::tasks::route_attribute(doc, id, key)?;
                if matches!(route, koru_core::tasks::AttributeRoute::Due) {
                    wrapper.run(doc, |ws| koru_core::tasks::clear_due(ws, id))?;
                } else {
                    // The priority door's other half — see the `set_attribute`
                    // arm. `before == after` is the guard that matters here:
                    // clearing a priority a task never had writes no op and
                    // owes no event.
                    let on_task = matches!(route, koru_core::tasks::AttributeRoute::PriorityOnTask);
                    let before = on_task.then(|| priority_of(doc, id)).flatten();
                    // `clear_attribute` is already guarded: an absent key
                    // writes no op, so an agent clearing what is not there does
                    // not leave a phantom undo step behind for the person at
                    // the keyboard.
                    doc.clear_attribute(id, key)?;
                    if on_task {
                        note_priority_changed(&mut wrapper, doc, id, before);
                    }
                }
            }
            EditOperation::AddTag {
                node_id,
                expected,
                tag,
                tag_id,
            } => {
                let id = node(node_id)?;
                validate_expected_text(doc, id, expected, "add_tag")?;
                let spec = TagSpec::read("add_tag", tag.as_ref(), tag_id.as_ref())?;
                let resolved = inline_context.attrs.tag(&spec).ok_or_else(|| ToolError {
                    code: "tag_unavailable".into(),
                    message: "the workspace tag table could not be reached to name that tag".into(),
                    details: None,
                })?;
                doc.add_tag(id, resolved)?;
            }
            EditOperation::RemoveTag {
                node_id,
                expected,
                tag,
                tag_id,
            } => {
                let id = node(node_id)?;
                validate_expected_text(doc, id, expected, "remove_tag")?;
                let spec = TagSpec::read("remove_tag", tag.as_ref(), tag_id.as_ref())?;
                // A name the table has never heard of removes nothing. It is
                // deliberately not an error and deliberately not a create: a
                // removal must not write to the tag table on its way past.
                if let Some(resolved) = inline_context.attrs.tag(&spec) {
                    doc.remove_tag(id, resolved)?;
                }
            }
        }
    }
    Ok(wrapper)
}

fn apply_initial_ops(
    doc: &mut WorkspaceDoc,
    root: NodeId,
    operations: &[InitialOperation],
    inline_context: &InlineContext,
) -> Result<(), ToolError> {
    if operations.is_empty() {
        return Err(ToolError::invalid(
            "initial_operations must be omitted or contain at least one operation",
        ));
    }
    let mut available = HashSet::from([root]);
    let mut inserted = HashSet::new();

    for operation in operations {
        let edit = match operation {
            InitialOperation::BotTag {
                node_id,
                expected,
                tag,
                tag_id,
                remove,
            } => {
                if !available.contains(&node(node_id)?) {
                    return Err(ToolError::invalid("seed tag target must already exist"));
                }
                if *remove {
                    EditOperation::RemoveTag {
                        node_id: node_id.clone(),
                        expected: expected.clone(),
                        tag: tag.clone(),
                        tag_id: tag_id.clone(),
                    }
                } else {
                    EditOperation::AddTag {
                        node_id: node_id.clone(),
                        expected: expected.clone(),
                        tag: tag.clone(),
                        tag_id: tag_id.clone(),
                    }
                }
            }
            InitialOperation::Insert {
                node_id,
                parent_id,
                after_node_id,
                kind,
                text,
            } => {
                let id = node(node_id.as_deref().unwrap_or_default())?;
                if available.contains(&id) {
                    return Err(ToolError::invalid(
                        "initial insert node_id must be fresh within the seed batch",
                    ));
                }
                let parent_id_value = node(parent_id)?;
                if !available.contains(&parent_id_value) {
                    return Err(ToolError::invalid(
                        "initial insert parent_id must name the document root or an earlier insert",
                    ));
                }
                if let Some(after) = after_node_id {
                    let after = node(after)?;
                    if !inserted.contains(&after) {
                        return Err(ToolError::invalid(
                            "initial insert after_node_id must name an earlier insert",
                        ));
                    }
                }
                EditOperation::Insert {
                    node_id: node_id.clone(),
                    parent_id: parent_id.clone(),
                    after_node_id: after_node_id.clone(),
                    kind: *kind,
                    text: text.clone(),
                }
            }
            InitialOperation::InsertInline {
                node_id,
                expected,
                at_utf8,
                inline,
            } => {
                let target = node(node_id)?;
                if !inserted.contains(&target) {
                    return Err(ToolError::invalid(
                        "initial insert_inline node_id must name an earlier insert",
                    ));
                }
                EditOperation::InsertInline {
                    node_id: node_id.clone(),
                    expected: expected.clone(),
                    at_utf8: *at_utf8,
                    inline: inline.clone(),
                }
            }
            InitialOperation::SetDone {
                node_id,
                expected,
                done,
            } => {
                let target = node(node_id)?;
                if !inserted.contains(&target) {
                    return Err(ToolError::invalid(
                        "initial set_done node_id must name an earlier insert",
                    ));
                }
                EditOperation::SetDone {
                    node_id: node_id.clone(),
                    expected: expected.clone(),
                    done: *done,
                }
            }
            InitialOperation::SetLanguage {
                node_id,
                expected,
                language,
            } => {
                let target = node(node_id)?;
                if !inserted.contains(&target) {
                    return Err(ToolError::invalid(
                        "initial set_language node_id must name an earlier insert",
                    ));
                }
                EditOperation::SetLanguage {
                    node_id: node_id.clone(),
                    expected: expected.clone(),
                    language: language.clone(),
                }
            }
            InitialOperation::SetAlign {
                node_id,
                expected,
                align,
            } => {
                let target = node(node_id)?;
                if !inserted.contains(&target) {
                    return Err(ToolError::invalid(
                        "initial set_align node_id must name an earlier insert",
                    ));
                }
                EditOperation::SetAlign {
                    node_id: node_id.clone(),
                    expected: expected.clone(),
                    align: *align,
                }
            }
            InitialOperation::SetMark {
                node_id,
                expected,
                start_utf8,
                end_utf8,
                mark,
                on,
            } => {
                let target = node(node_id)?;
                if !inserted.contains(&target) {
                    return Err(ToolError::invalid(
                        "initial set_mark node_id must name an earlier insert",
                    ));
                }
                EditOperation::SetMark {
                    node_id: node_id.clone(),
                    expected: expected.clone(),
                    start_utf8: *start_utf8,
                    end_utf8: *end_utf8,
                    mark: *mark,
                    on: *on,
                }
            }
            InitialOperation::SetCalloutLook {
                node_id,
                expected,
                icon,
                color,
            } => {
                let target = node(node_id)?;
                if !inserted.contains(&target) {
                    return Err(ToolError::invalid(
                        "initial set_callout_look node_id must name an earlier insert",
                    ));
                }
                EditOperation::SetCalloutLook {
                    node_id: node_id.clone(),
                    expected: expected.clone(),
                    icon: icon.clone(),
                    color: color.clone(),
                }
            }
        };
        // Seeding produces no task activity, and cannot: `InitialOperation`
        // carries no attribute operation at all (there is nothing here that
        // could set a due), and its `set_done` names a node inserted moments
        // ago in this same batch, which is therefore not a task. Should that
        // vocabulary ever grow one, the `create_document` arm has to deliver
        // this wrapper after `seed_document` — the durability point on that
        // path — the way `edit_document` delivers after `persist`.
        let seeded = apply_ops(doc, std::slice::from_ref(&edit), inline_context)?;
        debug_assert!(
            seeded.is_empty(),
            "an initial operation produced task activity nothing delivers",
        );
        if let InitialOperation::Insert { node_id, .. } = operation {
            let id = node(node_id.as_deref().unwrap_or_default())?;
            available.insert(id);
            inserted.insert(id);
        }
    }
    Ok(())
}

/// Hash the semantic create input, not its incidental JSON spelling or the
/// retry key which indexes the hash. This makes an explicit `kind: "page"`
/// equal to the default and UUID case differences equal to the same identity.
fn create_request_hash(
    request: &CreateDocumentRequest,
    workspace: StoreWorkspaceId,
) -> Result<String, ToolError> {
    let mut value = serde_json::to_value(request).map_err(|error| {
        ToolError::invalid(format!("could not identify create request: {error}"))
    })?;
    let object = value
        .as_object_mut()
        .expect("CreateDocumentRequest serializes as an object");
    object.remove("idempotency_key");
    object.insert("workspace_id".into(), Value::String(workspace.to_storage()));
    object.insert(
        "kind".into(),
        Value::String(request.kind.as_deref().unwrap_or("page").to_owned()),
    );
    normalize_request_uuids(&mut value);
    let bytes = serde_json::to_vec(&value).map_err(|error| {
        ToolError::invalid(format!("could not identify create request: {error}"))
    })?;
    Ok(koru_store_core::checksum(&bytes))
}

fn normalize_request_uuids(value: &mut Value) {
    match value {
        Value::Array(values) => values.iter_mut().for_each(normalize_request_uuids),
        Value::Object(fields) => {
            for (name, value) in fields {
                if matches!(
                    name.as_str(),
                    "workspace_id"
                        | "root_node_id"
                        | "node_id"
                        | "parent_id"
                        | "after_node_id"
                        | "document_id"
                        | "parent_document_id"
                ) && let Value::String(raw) = value
                    && let Ok(id) = uuid::Uuid::parse_str(raw)
                {
                    *raw = id.to_string();
                }
                normalize_request_uuids(value);
            }
        }
        _ => {}
    }
}

/// The deadline a due route hands `set_due`, or the model's own refusal.
///
/// `set_due` takes a `Temporal` because a due **is** one; a value of some other
/// shape never had a chance of being a deadline. Which is not this layer's
/// sentence to compose: the key's definition already decides what fits it — the
/// same authority that refuses a floating wall clock — so ask it, and fall back
/// only if it somehow accepts a value that is not temporal at all.
fn due_value(key: &str, value: AttrValue) -> Result<koru_core::Temporal, ToolError> {
    if let Some(temporal) = value.temporal() {
        return Ok(temporal);
    }
    let why = koru_core::attributes::system_definition(key)
        .and_then(|def| koru_core::attributes::validate(&def, &value).err())
        .unwrap_or_else(|| "must be a date or a zoned date and time".to_owned());
    Err(ToolError::from(koru_core::StoreError::AttributeRejected {
        key: key.to_owned(),
        why,
    }))
}

/// The precondition every edit carries, for a block that has text to compare.
/// An image (or any block that holds no text) has none, so there is nothing
/// to be stale about and `expected` is not checked: the node id is the target.
fn validate_expected_if_text(
    doc: &WorkspaceDoc,
    id: NodeId,
    expected: &str,
    operation: &str,
) -> Result<(), ToolError> {
    if doc.read(id)?.content.as_text().is_none() {
        return Ok(());
    }
    validate_expected_text(doc, id, expected, operation)
}

/// The one emoji a callout's `icon` names, spelled the way Koru stores it, or
/// `None` for the default. Anything else is refused: the box would draw a
/// word beside its first line.
fn callout_icon(icon: Option<&str>) -> Result<Option<&'static str>, ToolError> {
    let Some(icon) = icon else {
        return Ok(None);
    };
    emojis::get(icon.trim())
        .map(|emoji| Some(emoji.as_str()))
        .ok_or_else(|| {
            ToolError::invalid(format!(
                "set_callout_look icon must be one emoji, not {icon:?}; null restores the default"
            ))
        })
}

/// The accent token a callout's `color` names, or `None` for the default tint.
fn callout_color(color: Option<&str>) -> Result<Option<&'static str>, ToolError> {
    let Some(color) = color else {
        return Ok(None);
    };
    koru_core::AccentColor::parse(color)
        .map(|accent| Some(accent.as_str()))
        .ok_or_else(|| {
            let tokens: Vec<_> = koru_core::AccentColor::ALL
                .iter()
                .map(|accent| accent.as_str())
                .collect();
            ToolError::invalid(format!(
                "set_callout_look color must be one of {}, not {color:?}; null restores the default",
                tokens.join(", ")
            ))
        })
}

fn validate_expected_text(
    doc: &WorkspaceDoc,
    id: NodeId,
    expected: &str,
    operation: &str,
) -> Result<(), ToolError> {
    let value = doc.read(id)?;
    let current = value
        .content
        .as_text()
        .ok_or_else(|| ToolError::invalid(format!("{operation} target is not text-shaped")))?;
    if current != expected {
        return Err(ToolError {
            code: "precondition_failed".into(),
            message: format!(
                "{operation} expected value does not match node {}; reread the document and retry",
                id.to_storage()
            ),
            details: Some(json!({"node_id":id.to_storage(), "retry":"read_document"})),
        });
    }
    Ok(())
}

fn after_index(
    doc: &WorkspaceDoc,
    parent: Parent,
    after: Option<&str>,
) -> Result<usize, ToolError> {
    match after {
        None => Ok(0),
        Some(value) => {
            let id = node(value)?;
            if doc.parent(id)? != parent {
                return Err(ToolError::invalid(
                    "after_node_id is not a child of parent_id",
                ));
            }
            Ok(doc.sibling_index(id)? + 1)
        }
    }
}

/// Resolve a sibling anchor in the coordinate system Loro sees *after* the
/// moved node has been lifted out. When a node moves forward among siblings,
/// removing it shifts the anchor left by one; using the pre-move ordinal would
/// place it one row too far down.
fn move_after_index(
    doc: &WorkspaceDoc,
    target: NodeId,
    parent: Parent,
    after: Option<&str>,
) -> Result<usize, ToolError> {
    let Some(value) = after else {
        return Ok(0);
    };
    let anchor = node(value)?;
    if anchor == target {
        return Err(ToolError::invalid(
            "after_node_id cannot name the moved node",
        ));
    }
    if doc.parent(anchor)? != parent {
        return Err(ToolError::invalid(
            "after_node_id is not a child of parent_id",
        ));
    }
    let mut index = doc.sibling_index(anchor)? + 1;
    if doc.parent(target)? == parent && doc.sibling_index(target)? < index {
        index -= 1;
    }
    Ok(index)
}

fn document_json(document: StoreDocumentId, doc: &WorkspaceDoc) -> Result<Value, ToolError> {
    // **The revision is taken before the nodes are read, not after.**
    // `WorkspaceDoc::runs` reaches a node's text through
    // `ensure_mergeable_text`, which *creates* that container when the node
    // has none — an image, an empty root — so walking a document mints Loro
    // operations in whichever peer this reader happens to be. Nothing
    // persists them, which is exactly why they must not be published:
    // answering the version measured after the walk hands a caller a
    // revision no replica has ever heard of, and the `edit_document` it
    // sends back with it is refused as `revision_conflict` against a
    // document that never saw those operations — the hazard
    // [`WorkspaceToolExecutor::join_for_edit`] keeps stamps off the read
    // path for. So `revision` is the document as it was joined.
    let revision = revision(doc);
    let mut nodes = Vec::new();
    let mut root_node_id = None;
    for (id, depth) in doc.walk_all()? {
        let value = doc.read(id)?;
        let parent = doc.parent(id)?;
        if parent == Parent::Root && value.kind == Kind::Document {
            root_node_id = Some(id.to_storage());
        }
        nodes.push(node_json(
            &value,
            parent,
            doc.sibling_index(id)?,
            depth,
            &doc.runs(id)?,
        ));
    }
    let root_node_id = root_node_id
        .ok_or_else(|| ToolError::invalid("document has no document-title root node"))?;
    Ok(json!({
        "document_id": document.to_storage(),
        "root_node_id": root_node_id,
        "revision":revision,
        // **The effective version, never the recorded one.** A document the
        // store made carries no marker — `WorkspaceDoc::create` is the only
        // thing that wrote one and it never ran for it — so the recorded value
        // is `None`, `null` on the wire, and a required integer in the schema
        // this tool publishes. Strict clients rejected the entire response;
        // permissive ones showed a document whose version was missing. Which
        // documents failed looked random and was not: it was exactly the ones
        // created after the store cutover.
        "schema_version":doc.effective_schema_version(),
        "nodes":nodes
    }))
}

fn diff_json(diff: &koru_history::DocumentDiff) -> Value {
    use koru_history::NodeChange;
    let changes: Vec<Value> = diff.changes.iter().map(|change| match change {
        NodeChange::Added(node) => json!({"type":"added", "after":semantic_node_json(node)}),
        NodeChange::Removed(node) => json!({"type":"removed", "before":semantic_node_json(node)}),
        NodeChange::Moved { before, after } => json!({"type":"moved", "before":semantic_node_json(before), "after":semantic_node_json(after)}),
        NodeChange::Reordered { before, after } => json!({"type":"reordered", "before":semantic_node_json(before), "after":semantic_node_json(after)}),
        NodeChange::Modified(change) => json!({
            "type":"modified",
            "before":semantic_node_json(&change.before),
            "after":semantic_node_json(&change.after),
            "kind_changed":change.kind_changed,
            "content_changed":change.content_changed,
            "metadata_changed":change.metadata_changed,
            "marks_changed":change.marks_changed,
            "text":change.text.iter().map(|span| json!({
                "type":match span.tag { koru_history::DiffTag::Equal => "equal", koru_history::DiffTag::Insert => "insert", koru_history::DiffTag::Delete => "delete" },
                "text":span.text,
            })).collect::<Vec<_>>(),
        }),
    }).collect();
    // `DocumentDiff::unchanged` is a **count of nodes**, and it was published
    // under a name that reads as a yes/no and a schema that declared one. A
    // number arrived where the contract promised a boolean and every comparison
    // was rejected. The count is the useful answer — a diff of four changes over
    // two hundred untouched blocks is a different thing from a diff of four over
    // five — so the name moved to match the value rather than the other way.
    json!({"unchanged_nodes":diff.unchanged, "changes":changes})
}

fn semantic_node_json(node: &koru_history::SemanticNode) -> Value {
    node_json(
        &node.node,
        node.parent,
        node.ordinal,
        node.depth,
        &node.runs,
    )
}

/// Shared typed content projection. Does not resolve references or load blobs.
pub fn project_node_content(content: &Content, runs: &[koru_core::TextRun]) -> Value {
    match content {
        Content::Text { text, attrs } => json!({
            "type":"text",
            "text":text,
            "attributes":attrs.iter().map(attr_json).collect::<Vec<_>>(),
            "runs":runs.iter().map(run_json).collect::<Vec<_>>(),
        }),
        Content::Blob {
            hash,
            mime,
            width,
            height,
            attrs,
        } => json!({
            "type":"blob",
            "hash":&hash.0,
            "mime":mime,
            "width":width,
            "height":height,
            "attributes":attrs.iter().map(attr_json).collect::<Vec<_>>(),
        }),
        Content::Embed { target } => json!({"type":"embed", "target":ref_json(target)}),
    }
}

fn node_json(
    node: &Node,
    parent: Parent,
    ordinal: usize,
    depth: usize,
    runs: &[koru_core::TextRun],
) -> Value {
    let content = project_node_content(&node.content, runs);
    let mut value = json!({
        "node_id":node.id.to_storage(),
        "parent_id":match parent { Parent::Root => None, Parent::Node(p) => Some(p.to_storage()) },
        "ordinal":ordinal,
        "depth":depth,
        "kind":node.kind.as_str(),
        "metadata":{
            "icon":node.meta.icon,
            "name":node.meta.name,
            "level_name":node.meta.level_name,
            "colour":node.meta.colour,
            "done":node.meta.done,
            "align":node.meta.align.map(|value| value.as_str()),
            "heading":node.meta.heading.map(|value| value.level()),
            "list_style":node.meta.list_style.map(|value| value.as_str()),
            "image_size":node.meta.image_size.map(|(width, height)| json!({"width":width,"height":height})),
            "language":node.meta.language,
            "table_layout":node.meta.table_layout.map(|value| value.as_str()),
            "trashed_at":node.meta.trashed_at,
            "origin":node.meta.origin.map(|value| value.to_storage()),
            "trashed_by":node.meta.trashed_by,
            "restored_by":node.meta.restored_by,
        },
        "content":content,
    });
    if let Some(diagram) = diagram_json(node) {
        value["diagram"] = diagram;
    }
    value
}

/// The `language` of a code block that is a diagram. Compared exactly, case
/// included, because it is what `set_language` stores and nothing normalises
/// it on the way in.
const MERMAID_LANGUAGE: &str = "mermaid";

/// The `diagram` field of a `mermaid` code block: whether its text draws, in
/// the shape `koru_diagram::Status` serialises to — `draws` with its counts,
/// or `not_parsed` at a line, `kind_not_drawn`, `too_large` or `empty`
/// (`MCP.md`, Diagrams). `None` for every other node, so the field is absent
/// rather than `null` where it does not apply.
///
/// It is a parse and a count against the default limits, never a layout,
/// which is what makes it affordable once per mermaid block on every read.
/// `node_json` serves `read_document`, `create_document`'s result and the
/// nodes of a `compare_document_versions` change, and each of them gets the
/// field for the same reason: an agent that wrote a diagram learns whether it
/// drew from the read it was going to make anyway. Serialising a `Status`
/// cannot fail, so the `ok()` is a type conversion, not a swallowed error.
fn diagram_json(node: &Node) -> Option<Value> {
    if node.kind != Kind::Code || node.meta.language.as_deref() != Some(MERMAID_LANGUAGE) {
        return None;
    }
    let Content::Text { text, .. } = &node.content else {
        return None;
    };
    serde_json::to_value(koru_diagram::inspect(
        text,
        &koru_diagram::Limits::default(),
    ))
    .ok()
}

/// One page of `list_tasks`, from the store's answer.
///
/// **`projected` is not republished, because it is `updating_workspaces` said
/// twice** — the store computes it as `updating.is_empty()`. Two spellings of
/// one fact in one response is the drift the wire's own `tags`/`groups` rule
/// avoids, and a client that wants the boolean can read the list it is derived
/// from.
fn task_page_json(response: TaskQueryResponse) -> Value {
    json!({
        "tasks": response.rows.iter().map(task_row_json).collect::<Vec<_>>(),
        "updating_workspaces": response
            .updating_workspaces
            .iter()
            .map(|workspace| workspace.to_storage())
            .collect::<Vec<_>>(),
        "next_after": response.next_after,
        "restarted": response.restarted,
    })
}

/// One task row.
///
/// **The triple is spelled out beside the `task:` string.** The reference is
/// the row's identity, its pagination cursor and its activity subject; the
/// three ids are what `read_document` and `edit_document` take. Publishing only
/// the reference would make every follow-up call begin by parsing a string this
/// surface documents nowhere else.
fn task_row_json(row: &koru_store_wire::tasks::TaskRow) -> Value {
    let value_of = |key: &str| row.attributes.iter().find(|attr| attr.role == key);
    json!({
        "task": row.task,
        "workspace_id": row.workspace.to_storage(),
        "document_id": row.document.to_storage(),
        "node_id": row.node,
        "node_kind": row.node_kind,
        "title": row.title,
        "breadcrumb": row.breadcrumb,
        "lifecycle": row.lifecycle,
        "due": value_of(koru_core::attributes::KEY_DUE).map(task_due_json),
        "priority": value_of(koru_core::attributes::KEY_PRIORITY).map(|attr| attr.value.clone()),
        "list": value_of(koru_core::attributes::KEY_LIST).map(|attr| attr.value.clone()),
        "document_trashed": row.document_trashed,
        "in_trash": row.in_trash,
    })
}

fn task_accent_color(op: &str, color: Option<&str>) -> Result<Option<&'static str>, ToolError> {
    let Some(color) = color else {
        return Ok(None);
    };
    koru_core::AccentColor::parse(color)
        .map(|accent| Some(accent.as_str()))
        .ok_or_else(|| {
            let tokens: Vec<_> = koru_core::AccentColor::ALL
                .iter()
                .map(|accent| accent.as_str())
                .collect();
            ToolError::invalid(format!(
                "{op} color must be one of {}, not {color:?}; null clears it",
                tokens.join(", ")
            ))
        })
}

fn parse_list_id(raw: &str) -> Result<koru_core::ids::ListId, ToolError> {
    koru_core::ids::ListId::parse(raw)
        .ok_or_else(|| ToolError::invalid(format!("invalid list_id UUID: {raw:?}")))
}

fn validate_task_list_name(raw: &str) -> Result<&str, ToolError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ToolError::invalid("task list name must not be empty"));
    }
    if trimmed.chars().count() > 200 || trimmed.chars().any(char::is_control) {
        return Err(ToolError::invalid(
            "task list name must be at most 200 characters without control characters",
        ));
    }
    Ok(trimmed)
}

fn task_list_node_json(node: &koru_core::system::ListNode) -> Value {
    json!({
        "list_id": node.entry.id.to_storage(),
        "name": node.entry.name,
        "color": node.entry.color,
        "parent_list_id": node.parent.map(|id| id.to_storage()),
        "order": node.entry.order,
    })
}

/// The task `create_task` / `update_task` wrote, as the edit left it, in a
/// `list_tasks` row's names and shapes — so a bridge serving `tasks` alone
/// sees what it did without a read it cannot make. Read from the document, not
/// the read model, which trails the edit.
fn task_json(
    doc: &WorkspaceDoc,
    workspace: StoreWorkspaceId,
    document: StoreDocumentId,
    id: NodeId,
) -> Result<Value, ToolError> {
    let node = doc.read(id)?;
    let fields = koru_core::tasks::TaskFields::of(&node);
    let text = node.content.as_text().unwrap_or_default();
    let tags: Vec<&str> = node
        .content
        .attrs()
        .iter()
        .filter(|attr| attr.role == koru_core::attributes::KEY_TAG)
        .filter_map(koru_core::Attr::as_text)
        .collect();
    Ok(json!({
        "workspace_id": workspace.to_storage(),
        "document_id": document.to_storage(),
        "node_id": id.to_storage(),
        "title": koru_title::resolve_title(text, node.meta.name.as_deref()),
        "lifecycle": fields.lifecycle.as_str(),
        "due": node.attr(koru_core::attributes::KEY_DUE).map(|attr| attr_json(attr)["value"].clone()),
        "priority": node.attr(koru_core::attributes::KEY_PRIORITY).and_then(koru_core::Attr::as_text),
        "list": node.attr(koru_core::attributes::KEY_LIST).and_then(koru_core::Attr::as_text),
        "color": node.attr(koru_core::attributes::KEY_COLOR).and_then(koru_core::Attr::as_text),
        "today": node.attr(koru_core::attributes::KEY_TODAY).is_some(),
        "tags": tags,
    }))
}

/// A deadline in **the same three shapes `read_document` publishes and
/// `set_attribute` accepts** (ADR-183), rebuilt from the read model's flat
/// `(kind, value, zone)` triple.
///
/// That equality is the point rather than a nicety: a `due` read here goes
/// straight back into an `edit_document` `set_attribute` with no translation,
/// so an agent that lists a task and moves its deadline never invents a fourth
/// spelling of a date. A kind this function does not know — a `koru.due` that
/// somehow holds text — is published verbatim rather than dropped, because a
/// value nobody can read is still evidence and an absent one is not.
fn task_due_json(attr: &koru_store_wire::attributes::AttributeRowValue) -> Value {
    match attr.kind.as_str() {
        "date" => json!({"type":"date", "value":attr.value}),
        "datetime_floating" => json!({"type":"datetime_floating", "wall":attr.value}),
        "datetime_zoned" => json!({
            "type":"datetime_zoned",
            // The read model stores the instant as decimal epoch-ms text.
            "instant_ms": attr.value.parse::<i64>().ok(),
            "timezone": attr.zone,
        }),
        other => json!({"type":other, "value":attr.value}),
    }
}

fn attr_json(attr: &koru_core::Attr) -> Value {
    let value = match &attr.value {
        koru_core::AttrValue::Date(value) => json!({"type":"date", "value":value.to_string()}),
        koru_core::AttrValue::Document(value) => json!({
            "type":"document",
            "document_id":value.document.to_storage(),
            "node_id":value.node.map(|id| id.to_storage()),
        }),
        koru_core::AttrValue::Ref(value) => json!({"type":"ref", "value":ref_json(value)}),
        koru_core::AttrValue::Url(value) => json!({"type":"url", "value":value}),
        koru_core::AttrValue::Text(value) => json!({"type":"text", "value":value}),
        // **Three temporal types, three JSON shapes** (ADR-183). There is no
        // `datetime` here that might carry a zone or might not: a tool reading
        // `datetime_zoned` knows the zone is there, and one reading
        // `datetime_floating` knows there is no zone to look for.
        koru_core::AttrValue::FloatingDateTime(wall) => {
            json!({"type":"datetime_floating", "wall":wall.to_storage()})
        }
        koru_core::AttrValue::ZonedDateTime(zoned) => {
            json!({"type":"datetime_zoned", "instant_ms":zoned.instant_ms(),
                   "timezone":zoned.zone().as_str()})
        }
        koru_core::AttrValue::Number(value) => json!({"type":"number", "value":value}),
        koru_core::AttrValue::Bool(value) => json!({"type":"bool", "value":value}),
    };
    json!({"attribute_id":attr.id.to_storage(), "role":attr.role, "label":attr.label, "value":value})
}

fn ref_json(value: &koru_core::Ref) -> Value {
    use koru_core::DocRef;
    let home = match value.home {
        None => Value::Null,
        Some(DocRef::Profile(id)) => json!({"type":"profile", "profile_id":id.to_storage()}),
        Some(DocRef::Workspace(id)) => json!({"type":"workspace", "workspace_id":id.to_storage()}),
        Some(DocRef::Document(id)) => json!({"type":"document", "document_id":id.to_storage()}),
        Some(DocRef::DocumentAt {
            profile,
            workspace,
            document,
        }) => json!({
            "type":"document_at", "profile_id":profile.to_storage(),
            "workspace_id":workspace.to_storage(), "document_id":document.to_storage(),
        }),
    };
    json!({"node_id":value.node.to_storage(), "home":home})
}

fn run_json(run: &koru_core::TextRun) -> Value {
    json!({
        "start_utf8":run.start.0,
        "end_utf8":run.end.0,
        "text":run.text,
        "bold":run.bold,
        "italic":run.italic,
        "underline":run.underline,
        "strike":run.strike,
        "code":run.code,
        "script":run.style.script.map(|value| value.as_str()),
        "size":run.style.size,
        "highlight":run.style.highlight,
        "pill_attribute_id":run.pill.map(|value| value.to_storage()),
    })
}
fn workspace(s: &str) -> Result<StoreWorkspaceId, ToolError> {
    StoreWorkspaceId::parse(s).ok_or_else(|| ToolError::invalid("workspace_id is not a UUID"))
}
fn parse_document_ref(s: &str) -> Option<StoreDocumentId> {
    if let Some(id) = StoreDocumentId::parse(s) {
        return Some(id);
    }
    match koru_link::parse(s) {
        Ok(koru_link::KoruLink::Document { document, .. }) => {
            Some(StoreDocumentId::from_uuid(document))
        }
        _ => None,
    }
}

fn document(s: &str) -> Result<StoreDocumentId, ToolError> {
    parse_document_ref(s).ok_or_else(|| ToolError::invalid("document_id is not a UUID"))
}
fn history(s: &str) -> Result<HistoryEntryId, ToolError> {
    HistoryEntryId::parse(s).ok_or_else(|| ToolError::invalid("entry_id is not a UUID"))
}
fn node(s: &str) -> Result<NodeId, ToolError> {
    NodeId::parse(s).ok_or_else(|| ToolError::invalid("node_id is not a UUID"))
}
fn parent(s: &str) -> Result<Parent, ToolError> {
    NodeId::parse(s)
        .map(Parent::Node)
        .ok_or_else(|| ToolError::invalid("parent_id is not a UUID"))
}
fn from<T: serde::de::DeserializeOwned>(value: Value) -> Result<T, ToolError> {
    serde_json::from_value(value).map_err(|e| ToolError::invalid(e.to_string()))
}

/// Return the canonical provider-neutral tool catalog used by MCP and Koru AI.
pub fn workspace_tool_catalog() -> Vec<WorkspaceTool> {
    let mut router = KoruMcp::tool_router();
    published_schema::compact_router(&mut router);
    router
        .list_all()
        .into_iter()
        .map(|tool| {
            let annotations = tool.annotations.unwrap_or_default();
            WorkspaceTool {
                name: tool.name.to_string(),
                title: tool
                    .title
                    .map(|title| title.to_string())
                    .unwrap_or_default(),
                description: tool
                    .description
                    .map(|description| description.to_string())
                    .unwrap_or_default(),
                input_schema: Value::Object(tool.input_schema.as_ref().clone()),
                // No tool publishes an output schema (ADR-433-compacttools);
                // every result is a JSON object, which is all this says.
                output_schema: json!({ "type": "object" }),
                // A read-only tool publishes `destructiveHint: false` and no
                // idempotent hint: MCP defines both as meaningful only when
                // `readOnlyHint` is false, but OpenAI's app directory needs
                // the destructive one on every tool (MCP.md, What
                // `tools/list` publishes). Reading changes nothing, so it is
                // neither destructive nor anything but idempotent.
                safety: {
                    let read_only = annotations.read_only_hint.unwrap_or(false);
                    ToolSafety {
                        read_only,
                        destructive: !read_only && annotations.destructive_hint.unwrap_or(true),
                        idempotent: read_only || annotations.idempotent_hint.unwrap_or(false),
                        open_world: annotations.open_world_hint.unwrap_or(false),
                    }
                },
            }
        })
        .collect()
}

/// Maximum display length (in Unicode scalar values) of an external MCP
/// client attribution label stored on a message sent to a Bot.
pub const MAX_EXTERNAL_SENDER_CHARS: usize = 80;

/// Format the display label shown on messages an outside MCP client sends to a
/// Bot. Combines the MCP `client_info.name` from the initialize handshake with
/// any explicit `--client-name` configured on `koru-mcp serve`.
pub fn format_external_sender(
    peer_client_name: Option<&str>,
    client_label: Option<&str>,
) -> String {
    let client = peer_client_name.and_then(pretty_mcp_client_name);
    let label = client_label.and_then(clean_sender_segment);
    let raw = match (client, label) {
        (Some(client), Some(label)) if !client.eq_ignore_ascii_case(&label) => {
            format!("External · {client} · {label}")
        }
        (Some(client), _) => format!("External · {client}"),
        (None, Some(label)) => format!("External · {label}"),
        (None, None) => "External agent".to_owned(),
    };
    truncate_sender_label(&raw, MAX_EXTERNAL_SENDER_CHARS)
}

fn clean_sender_segment(raw: &str) -> Option<String> {
    let mut out = String::new();
    let mut prev_space = true;
    for ch in raw.chars() {
        if ch.is_control() || ch.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    let trimmed = out.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

fn pretty_mcp_client_name(raw: &str) -> Option<String> {
    let cleaned = clean_sender_segment(raw)?;
    let lower = cleaned.to_ascii_lowercase();
    let canonical = match lower.as_str() {
        "claude-code" | "claude code" | "claudecode" => Some("Claude Code"),
        "claude-desktop" | "claude desktop" | "claude-ai" | "claude" => Some("Claude"),
        "codex" | "codex-cli" | "openai-codex" | "codex-mcp-client" => Some("Codex"),
        "cursor" | "cursor-vscode" => Some("Cursor"),
        "windsurf" => Some("Windsurf"),
        "antigravity" | "antigravity-cli" => Some("Antigravity"),
        "chatgpt" | "chatgpt-desktop" => Some("ChatGPT"),
        "opencode" | "open-code" => Some("OpenCode"),
        "cline" => Some("Cline"),
        "zed" => Some("Zed"),
        "vscode" | "visual-studio-code" => Some("VS Code"),
        "gemini-cli" | "gemini" => Some("Gemini CLI"),
        _ => None,
    };
    if let Some(name) = canonical {
        return Some(name.to_owned());
    }
    // Leave mixed-case brand names (e.g. "Devin", "MyAgent") intact; only
    // title-case kebab/snake/all-lowercase identifiers.
    let has_upper = cleaned.chars().any(|c| c.is_ascii_uppercase());
    if has_upper && !cleaned.contains(['-', '_']) {
        return Some(cleaned);
    }
    let words: Vec<String> = cleaned
        .split(|c: char| c == '-' || c == '_' || c.is_whitespace())
        .filter(|w| !w.is_empty())
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                Some(first) if !word.chars().any(|c| c.is_ascii_uppercase()) => {
                    let mut titled = first.to_uppercase().to_string();
                    titled.push_str(chars.as_str());
                    titled
                }
                _ => word.to_owned(),
            }
        })
        .collect();
    if words.is_empty() {
        None
    } else {
        Some(words.join(" "))
    }
}

fn truncate_sender_label(label: &str, max_chars: usize) -> String {
    if label.chars().count() <= max_chars {
        return label.to_owned();
    }
    let mut out: String = label.chars().take(max_chars.saturating_sub(1)).collect();
    let trimmed = out.trim_end().to_owned();
    out = trimmed;
    out.push('…');
    out
}

#[derive(Clone)]
pub struct KoruMcp {
    executor: WorkspaceToolExecutor,
    context: RequestContext,
    // Read by the `#[tool_handler(router = self.tool_router)]` expansion, which
    // serves tools from this (compacted) router instead of rebuilding one.
    tool_router: ToolRouter<Self>,
    // Whether `tools/list` answers in pages under `tool_pages::PAGE_BYTES`
    // or in one reply (ADR-433-compacttools).
    paged_tools: bool,
    // The toolsets this bridge serves; the router has every other tool
    // disabled, so it is neither listed nor called.
    toolsets: Toolsets,
    // Handler families implemented by this MCP server instance.
    families: HandlerFamilies,
    // Optional transport-free Bot-domain port for Person Bot tools (M3).
    bot_tools: Option<Arc<dyn bot_tools::BotTools>>,
    // True when this server is running for Koru's own in-app chat or a direct
    // in-process host rather than an outside MCP client relay session.
    internal_session: bool,
    // Optional human-readable label configured via `koru-mcp --client-name`.
    client_label: Option<String>,
}
impl KoruMcp {
    fn mini_app_call(&self, name: &str, arguments: Value) -> CallToolResult {
        if !koru_features::mini_apps() {
            return CallToolResult::structured_error(json!({
                "code": "mini_app_unavailable",
                "message": "Mini-apps are disabled in this build.",
            }));
        }
        if let Some(refusal) = self.toolsets.refusal(name) {
            return refusal;
        }
        match mini_apps::request(name, arguments) {
            Ok(request) => self.call("mini_app_tool", request),
            Err(error) => {
                CallToolResult::structured_error(json!({"code":error.code,"message":error.message}))
            }
        }
    }
    /// In-memory bridge seam: identical parser/authorization/backend dispatch
    /// as tools/call, without starting a transport or opening a Store.
    #[cfg(feature = "test-support")]
    pub fn mini_app_call_for_test(&self, name: &str, arguments: Value) -> CallToolResult {
        self.mini_app_call(name, arguments)
    }
    pub fn new(backend: Arc<dyn Backend>, context: RequestContext) -> Self {
        let mut tool_router = Self::tool_router();
        published_schema::compact_router(&mut tool_router);
        Self {
            executor: WorkspaceToolExecutor::new(backend),
            context,
            tool_router,
            paged_tools: PAGED_TOOLS_BY_DEFAULT,
            toolsets: Toolsets::all(),
            families: HandlerFamilies::local_mcp_m2(),
            bot_tools: None,
            internal_session: true,
            client_label: None,
        }
    }

    /// Configure whether this MCP session belongs to Koru's own in-app chat
    /// (`internal == true`) or an outside MCP client, along with any optional
    /// `--client-name` label.
    pub fn with_session_origin(mut self, internal: bool, client_label: Option<String>) -> Self {
        self.internal_session = internal;
        self.client_label = client_label;
        self
    }

    /// Select which handler families this MCP server exposes.
    pub fn with_families(mut self, families: HandlerFamilies) -> Self {
        self.families = families;
        self
    }

    /// Attach the transport-free Bot-domain port used when
    /// `HandlerFamily::BotDomain` is enabled.
    pub fn with_bot_tools(mut self, bot_tools: Arc<dyn bot_tools::BotTools>) -> Self {
        self.bot_tools = Some(bot_tools);
        self
    }

    /// Serve `tools/list` in pages, or in one reply.
    pub fn with_paged_tools(mut self, paged: bool) -> Self {
        self.paged_tools = paged;
        self
    }

    /// Serve only `toolsets`' tools: the others are not listed, and a call to
    /// one is refused with the toolset that holds it.
    pub fn with_toolsets(mut self, toolsets: Toolsets) -> Self {
        for set in Toolset::ALL {
            for tool in set.tools() {
                if mini_apps::NAMES.contains(tool) {
                    continue;
                }
                if toolsets.contains(set) {
                    self.tool_router.enable_route(tool);
                } else {
                    self.tool_router.disable_route(*tool);
                }
            }
        }
        self.toolsets = toolsets;
        self
    }

    /// The contract's table of contents, with which toolsets are on when
    /// some are off. Every other documentation answer is unchanged.
    fn with_toolsets_note(&self, mut answer: Value) -> Value {
        if let (Some(note), Some(_)) = (self.toolsets.note(), answer.get("sections"))
            && let Some(text) = answer["text"].as_str()
        {
            answer["text"] = Value::String(format!("{text}\n\n{note}"));
        }
        answer
    }
    fn call<T: serde::Serialize>(&self, name: &str, value: T) -> CallToolResult {
        let started = Instant::now();
        let group = Toolset::of(name).map(Toolset::name).unwrap_or("unknown");
        tracing::debug!(tool = name, group, caller = "person", "tool started");
        let value = serde_json::to_value(value).map_err(|e| ToolError::invalid(e.to_string()));
        // rmcp dispatches this synchronous handler on its Tokio runtime. The
        // local backend deliberately uses the Store's blocking client, so run
        // it on an ordinary scoped thread rather than nesting Reqwest's private
        // runtime inside the transport runtime. A future async cloud backend
        // can replace this adapter without changing the tool contract.
        let result = value.and_then(|value| {
            std::thread::scope(|scope| {
                scope
                    .spawn(|| self.executor.invoke(&self.context, name, value))
                    .join()
                    .unwrap_or_else(|_| {
                        Err(ToolError {
                            code: "internal_error".into(),
                            message: "the Koru backend worker stopped unexpectedly".into(),
                            details: None,
                        })
                    })
            })
        });
        let elapsed = started.elapsed();
        match result {
            // MCP structuredContent is a JSON object. rmcp accepts any
            // serde_json::Value here, which allowed a Store list to escape as
            // a bare array: permissive clients displayed it, while Claude
            // correctly rejected the tools/call response. List tools expose
            // named envelopes; this fallback keeps every future backend and
            // error path protocol-shaped even if one returns a scalar/array.
            Ok(value @ Value::Object(_)) => {
                tracing::debug!(
                    tool = name,
                    group,
                    caller = "person",
                    outcome = "ok",
                    elapsed_ms = elapsed.as_secs_f64() * 1_000.0,
                    "tool completed"
                );
                CallToolResult::structured(value)
            }
            Ok(value) => {
                tracing::debug!(
                    tool = name,
                    group,
                    caller = "person",
                    outcome = "ok",
                    elapsed_ms = elapsed.as_secs_f64() * 1_000.0,
                    "tool completed"
                );
                CallToolResult::structured(json!({ "result": value }))
            }
            Err(e) => {
                tracing::warn!(
                    tool = name,
                    group,
                    caller = "person",
                    outcome = %e.code,
                    elapsed_ms = elapsed.as_secs_f64() * 1_000.0,
                    "tool failed"
                );
                let mut error = json!({"code":e.code,"message":e.message});
                if let (Value::Object(object), Some(details)) = (&mut error, e.details) {
                    object.insert("details".into(), details);
                }
                CallToolResult::structured_error(error)
            }
        }
    }
}

#[tool_router]
impl KoruMcp {
    #[tool(
        title = "Read Koru model documentation",
        description = "No arguments: koru://docs/essentials, to read before the first mutation. uri koru://docs/model lists the sections; section answers one by slug. For hosts without MCP resources.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    fn get_documentation(&self, Parameters(a): Parameters<DocumentationRequest>) -> CallToolResult {
        let mut result = self.call("get_documentation", a);
        if let Some(answer) = result.structured_content.take() {
            result.structured_content = Some(self.with_toolsets_note(answer));
        }
        // The markdown itself is the text block, not a JSON line with the
        // markdown escaped inside it, so an agent reads it as written instead
        // of unescaping it first. The structured copy keeps the published
        // `{uri, mime_type, section?, text}` shape.
        if let Some(text) = result
            .structured_content
            .as_ref()
            .and_then(|value| value["text"].as_str())
        {
            result.content = vec![rmcp::model::ContentBlock::text(text.to_owned())];
        }
        result
    }

    #[tool(
        title = "Search Koru documents",
        description = "Search titles, blocks and attribute values in workspace_ids (empty: all). On hosted Cloud MCP, titles cover listed documents, while content covers only documents opened through MCP; search_coverage reports the counts. tags are tag names and a parent matches its children; a #tag in query becomes a tag filter. An attributes filter names a key, an op (is, one_of, before, after, between, exists, missing) and every kind it covers (date, datetime_floating, datetime_zoned, number, bool, ref, url, text, select): a window over date alone misses a timed datetime_zoned deadline, so give numeric_values in epoch ms beside values. page_size is at most 200; pass next_offset back as offset. Read koru://docs/model before building a filter.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    fn search_documents(
        &self,
        Parameters(a): Parameters<SearchDocumentsRequest>,
    ) -> CallToolResult {
        self.call("search_documents", a)
    }
    #[tool(
        title = "List Koru workspaces",
        description = "List the Koru workspaces this principal can reach.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    fn list_workspaces(&self) -> CallToolResult {
        self.call("list_workspaces", json!({}))
    }
    #[tool(
        title = "List Koru documents",
        description = "List a workspace's documents without opening their content, and its Koru folders (folders, empty ones included); a document's parent is its folder or parent document.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    fn list_documents(&self, Parameters(a): Parameters<WorkspaceRequest>) -> CallToolResult {
        self.call("list_documents", a)
    }
    #[tool(
        title = "List Koru tasks",
        description = "List tasks in workspace_ids (empty: all): open by default, soonest due first. Hosted Cloud MCP returns task_index_incomplete when document bodies are unopened. Rows contain task reference, workspace_id, document_id, node_id, title, breadcrumb, lifecycle, due, priority and list. Filter due with dates {after, before} for days and wall clocks or instants {after_ms, before_ms} for zoned deadlines; either excludes the other. min_priority orders low < medium < high < urgent; list is a list id (from list_task_lists); limit is at most 500. Page with cursor = next_after; restarted means the cursor row stopped matching and this is page one; updating_workspaces may be behind. Create, update or delete tasks with create_task, update_task and delete_task.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    fn list_tasks(&self, Parameters(a): Parameters<ListTasksRequest>) -> CallToolResult {
        self.call("list_tasks", a)
    }
    #[tool(
        title = "List Koru task lists",
        description = "List all live task lists in a workspace in rail order, with list_id, name, color, parent_list_id and order. Use list_id with list_tasks, create_task, update_task or update_task_list.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    fn list_task_lists(&self, Parameters(a): Parameters<WorkspaceRequest>) -> CallToolResult {
        self.call("list_task_lists", a)
    }
    #[tool(
        title = "Create a Koru task list",
        description = "Create a task list in a workspace with a name, optional swatch color (red, orange, yellow, green, teal, blue, purple, pink, gray) and optional parent_list_id for nesting. If a live sibling already has the same name, returns that list with created=false without changing it.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    fn create_task_list(&self, Parameters(a): Parameters<CreateTaskListRequest>) -> CallToolResult {
        self.call("create_task_list", a)
    }
    #[tool(
        title = "Update a Koru task list",
        description = "Rename a Koru task list and/or set or clear its swatch color (red, orange, yellow, green, teal, blue, purple, pink, gray; null clears to default). Tasks in the list stay attached automatically.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    fn update_task_list(&self, Parameters(a): Parameters<UpdateTaskListRequest>) -> CallToolResult {
        self.call("update_task_list", a)
    }
    #[tool(
        title = "Create a standalone Koru task",
        description = "Create a standalone task directly in the workspace without creating a document. Supports optional due ({type:date,value:YYYY-MM-DD} or {type:datetime_zoned,instant_ms,timezone:IANA}), priority (low, medium, high, urgent), list (list_id from list_task_lists or create_task_list), color (red, orange, yellow, green, teal, blue, purple, pink, gray), tags (array of tag names), today (pin to Today) and done (mark completed). Answers the revision and the created task.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    fn create_task(&self, Parameters(a): Parameters<CreateTaskRequest>) -> CallToolResult {
        self.call("create_task", a)
    }
    #[tool(
        title = "Update a Koru task",
        description = "Change one task (standalone or in a document) by a list_tasks row's workspace_id, document_id and node_id; expected is the row's title, or the node's exact text. Supports title (rename), done (complete/reopen), due ({type:date,value:YYYY-MM-DD} or {type:datetime_zoned,instant_ms,timezone:IANA}), priority (low, medium, high, urgent), list (list_id to add/move into a list), color (red, orange, yellow, green, teal, blue, purple, pink, gray) and today (pin/unpin Today); null clears due (the task stays), priority, list or color, and absent leaves it. No base_revision: on stale_node or precondition_failed, list_tasks again. Answers the edit's revision and history and the task as it now is.",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    fn update_task(&self, Parameters(a): Parameters<UpdateTaskRequest>) -> CallToolResult {
        self.call("update_task", a)
    }
    #[tool(
        title = "Delete a Koru task",
        description = "Permanently delete one task (standalone or in a document) by a list_tasks row's workspace_id, document_id and node_id; expected is the row's title, or the node's exact text. On stale_node or precondition_failed, list_tasks again.",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    fn delete_task(&self, Parameters(a): Parameters<DeleteTaskRequest>) -> CallToolResult {
        self.call("delete_task", a)
    }
    #[tool(
        title = "List Koru files",
        description = "List workspace files with stable ids, names, MIME types, sizes, blob hashes and note ids.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    fn list_files(&self, Parameters(a): Parameters<WorkspaceRequest>) -> CallToolResult {
        self.call("list_files", a)
    }
    #[tool(
        title = "Search Koru files",
        description = "Search workspace files by a case-insensitive filename fragment. limit is at most 200 (default 50).",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    fn search_files(&self, Parameters(a): Parameters<SearchFilesRequest>) -> CallToolResult {
        self.call("search_files", a)
    }
    #[tool(
        title = "Get Koru file metadata",
        description = "Get metadata for one workspace file without reading its bytes.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    fn get_file(&self, Parameters(a): Parameters<FileRequest>) -> CallToolResult {
        self.call("get_file", a)
    }
    #[tool(
        title = "Read a Koru file",
        description = "Read up to 1 MiB of a workspace file as base64 from offset (default 0). Continue from the next offset until eof.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    fn read_file(&self, Parameters(a): Parameters<ReadFileRequest>) -> CallToolResult {
        self.call("read_file", a)
    }
    #[tool(
        title = "List folders on disk",
        description = "List the folders on this computer that a workspace holds (added in Koru as External folder): folder_id, name, path, access. access is read, or read_write where the owner set the folder's MCP access to Read and write. Koru's own folders are in list_documents.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    fn list_external_folders(&self, Parameters(a): Parameters<WorkspaceRequest>) -> CallToolResult {
        self.call(external_folders::LIST_FOLDERS, a)
    }
    #[tool(
        title = "List a folder on disk",
        description = "List what is in a folder on disk: name, path, kind (folder, file, link), bytes. path is relative to the folder with / between names; empty is the folder itself.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    fn list_external_folder(
        &self,
        Parameters(a): Parameters<external_folders::FolderRequest>,
    ) -> CallToolResult {
        self.call(external_folders::LIST_ENTRIES, a)
    }
    #[tool(
        title = "Search folders on disk",
        description = "Search a workspace's folders on disk by name and file text. limit is at most 100 (default 50). Each hit has folder_id and path for read_external_file.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    fn search_external_files(
        &self,
        Parameters(a): Parameters<external_folders::SearchRequest>,
    ) -> CallToolResult {
        self.call(external_folders::SEARCH, a)
    }
    #[tool(
        title = "Read a file on disk",
        description = "Read up to 1 MiB of a file in a folder on disk from offset (default 0): text when it is UTF-8, else base64. Continue from the next offset until eof. fingerprint names the file as read, for write_external_file.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    fn read_external_file(
        &self,
        Parameters(a): Parameters<external_folders::ReadRequest>,
    ) -> CallToolResult {
        self.call(external_folders::READ, a)
    }
    #[tool(
        title = "Write a file on disk",
        description = "Write a whole UTF-8 text file, at most 1 MiB, in a folder whose access is read_write. Without fingerprint it creates a new file and refuses a name that exists. To save over a file, pass the fingerprint read_external_file answered; a file changed since then is refused (changed_on_disk): read it again.",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    fn write_external_file(
        &self,
        Parameters(a): Parameters<external_folders::WriteRequest>,
    ) -> CallToolResult {
        self.call(external_folders::WRITE, a)
    }
    #[tool(
        title = "Create a folder on disk",
        description = "Create an empty folder at path, in a folder whose access is read_write. The folder it goes in must exist.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    fn create_external_folder(
        &self,
        Parameters(a): Parameters<external_folders::EntryRequest>,
    ) -> CallToolResult {
        self.call(external_folders::CREATE_FOLDER, a)
    }
    #[tool(
        title = "Rename a file or folder on disk",
        description = "Rename a file or folder, in a folder whose access is read_write. It stays in the folder it is in and never replaces another item.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    fn rename_external_entry(
        &self,
        Parameters(a): Parameters<external_folders::RenameRequest>,
    ) -> CallToolResult {
        self.call(external_folders::RENAME, a)
    }
    #[tool(
        title = "Move a file or folder on disk to the Recycle Bin",
        description = "Move a file or folder to the operating system's Recycle Bin, in a folder whose access is read_write. Nothing is deleted permanently.",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    fn recycle_external_entry(
        &self,
        Parameters(a): Parameters<external_folders::EntryRequest>,
    ) -> CallToolResult {
        self.call(external_folders::RECYCLE, a)
    }
    #[tool(
        title = "Read a Koru document",
        description = "Read a document as an exhaustive preorder typed-node tree plus the opaque revision token edits need.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    fn read_document(&self, Parameters(a): Parameters<DocumentRequest>) -> CallToolResult {
        self.call("read_document", a)
    }
    #[tool(
        title = "Create a Koru document",
        description = "Atomically create a document, optionally seeded, and return it as read_document does. parent_document_id nests it (absent: workspace root); kind is page or absent. A UUID idempotency_key replays the same request for seven days. initial_operations, when sent, are non-empty, target the title node or earlier inserts only, and replace the blank first paragraph. root_node_id and insert node_ids are omitted or local names (an omitted root is \"root\"); created maps each to its minted UUID. Operations follow edit_document. Read koru://docs/essentials before the first mutation; rules: get_documentation section creating-a-complete-document.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    fn create_document(&self, Parameters(a): Parameters<CreateDocumentRequest>) -> CallToolResult {
        self.call("create_document", a)
    }
    #[tool(
        title = "Ensure a Koru file's note",
        description = "Answer a workspace file's one note, creating it when the file has none; created says which happened. The note is an ordinary document for read_document and edit_document, found through the file's note_id and never listed by list_documents.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    fn ensure_file_note(&self, Parameters(a): Parameters<FileRequest>) -> CallToolResult {
        self.call("ensure_file_note", a)
    }
    #[tool(
        title = "Edit a Koru document",
        description = "Apply operations atomically at base_revision from the latest read_document. Read koru://docs/essentials before the first mutation. Existing-node ops send expected, its exact current text (\"\" for an image); on stale_node or a mismatch, reread and retry. New node_id is omitted or a local name mapped in created. parent_id is the title node for body blocks, never the absolute CRDT root; after_node_id is a sibling or null for first (numeric ordinals are unsupported). *_utf8 are UTF-8 byte offsets on char boundaries. Value shapes & colors: get_documentation sections typed-blocks-text-and-ordering, attributes-and-tags, tasks.",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    fn edit_document(&self, Parameters(a): Parameters<EditDocumentRequest>) -> CallToolResult {
        self.call("edit_document", a)
    }
    #[tool(
        title = "Begin an image upload",
        description = "Mint a short-lived upload for one workspace. PUT the raw PNG, JPEG, GIF or WebP (at most 8 MiB) to upload.url with upload.headers.authorization. Do not send the bytes to a tool. The token expires at expires_at and is not a store or account credential. Then add_image or replace_image with upload_id. Read koru://docs/essentials before the first mutation.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    fn create_image_upload(
        &self,
        Parameters(a): Parameters<CreateImageUploadRequest>,
    ) -> CallToolResult {
        self.call("create_image_upload", a)
    }
    #[tool(
        title = "Add an image to a document",
        description = "Insert a completed image upload as one block at base_revision from the latest read_document. upload_id comes from create_image_upload after the PUT; do not send bytes. node_id is a UUID you choose so a lost response is not a second image, or omit it. parent_id is the title node or a block; after_node_id is a sibling, null for first. caption sets metadata.name. Answers revision, node_id, hash, mime, width, height, size and caption. Read koru://docs/essentials before the first mutation.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    fn add_image(&self, Parameters(a): Parameters<AddImageRequest>) -> CallToolResult {
        self.call("add_image", a)
    }
    #[tool(
        title = "Replace an image's bytes",
        description = "Replace one existing image block's bytes with a completed upload, keeping its node_id and place. caption, when sent, sets metadata.name; omit it to leave the name. A lost response with the same upload and node returns replayed and does not insert another block. A stale base_revision is refused when the image is not already this upload. Read koru://docs/essentials before the first mutation.",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    fn replace_image(&self, Parameters(a): Parameters<ReplaceImageRequest>) -> CallToolResult {
        self.call("replace_image", a)
    }
    #[tool(
        title = "Extract blocks to a document",
        description = "Move complete block subtrees (source_node_id, then extra_source_node_ids; none an ancestor of another) into exactly one of a new document (new_document_title) or an existing one (target_document_id, at its top or first under under_node_id), leaving one /document link in their place. expected is source_node_id's exact current text and base_revision the source's. Read koru://docs/essentials before the first mutation.",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    fn extract_to_document(
        &self,
        Parameters(a): Parameters<ExtractToDocumentRequest>,
    ) -> CallToolResult {
        self.call("extract_to_document", a)
    }
    #[tool(
        title = "Save a document version",
        description = "Save a pinned manual version of the current document state. Read koru://docs/essentials before the first mutation.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    fn save_document_version(
        &self,
        Parameters(a): Parameters<SaveVersionRequest>,
    ) -> CallToolResult {
        self.call("save_document_version", a)
    }
    #[tool(
        title = "List document versions",
        description = "List durable document history markers, newest first.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    fn list_document_versions(&self, Parameters(a): Parameters<DocumentRequest>) -> CallToolResult {
        self.call("list_document_versions", a)
    }
    #[tool(
        title = "Compare document versions",
        description = "Compare two durable versions using Koru's typed node model, not Markdown.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    fn compare_document_versions(
        &self,
        Parameters(a): Parameters<CompareRequest>,
    ) -> CallToolResult {
        self.call("compare_document_versions", a)
    }
    #[tool(
        title = "Restore a document version",
        description = "Restore a durable version at base_revision by creating forward-moving CRDT operations, with paired history boundaries. Read koru://docs/essentials before the first mutation.",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    fn restore_document_version(
        &self,
        Parameters(a): Parameters<RestoreRequest>,
    ) -> CallToolResult {
        self.call("restore_document_version", a)
    }

    #[tool(
        title = "List Koru AI chats",
        description = "List chats visible to connected assistants, newest first. Private chats are omitted.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    fn list_chats(&self, Parameters(a): Parameters<ListChatsToolRequest>) -> CallToolResult {
        self.call("list_chats", a)
    }

    #[tool(
        title = "Search Koru AI chats",
        description = "Search finalized responses in chats visible to connected assistants. Private chats are omitted and queries are not logged.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    fn search_chats(&self, Parameters(a): Parameters<SearchChatsToolRequest>) -> CallToolResult {
        self.call("search_chats", a)
    }

    #[tool(
        title = "Read a Koru AI chat",
        description = "Read a bounded page of terminal messages, newest page first and chronological within each page. Private chats appear not found.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    fn read_chat(&self, Parameters(a): Parameters<ReadChatToolRequest>) -> CallToolResult {
        self.call("read_chat", a)
    }
}

/// Whether a bridge pages `tools/list` unless told otherwise. Off: Kimi
/// 2.0.0 and Codex 0.156.1 read the first page and never send `nextCursor`
/// back, so paging would hide 17 of 21 tools from both (ADR-433-compacttools).
pub const PAGED_TOOLS_BY_DEFAULT: bool = false;

/// What every client is told at `initialize`. A bridge started with some
/// toolsets off adds which are on ([`Toolsets::note`]).
const SERVER_INSTRUCTIONS: &str = "Read koru://docs/essentials before the first mutation; koru://docs/model lists the contract's sections, each read on its own as koru://docs/model/<slug>. Both are standard MCP resources and the get_documentation compatibility tool (no arguments: the essentials; section: one section). Read and edit Koru's typed node model, never raw CRDT operations. Always read a fresh revision before mutation; use node ids and after_node_id, never numeric remote positions. On stale_node, reread the document, remap the intended block, and retry. Use insert_inline for /document references and extract_to_document for a cross-document move; never insert kind=document into a body.";

#[tool_handler(router = self.tool_router)]
impl ServerHandler for KoruMcp {
    /// What rmcp's generated `call_tool` does, after refusing a tool whose
    /// toolset is off by name, as an `isError` tool result: the router alone
    /// would answer a "tool not found" protocol error, which tells an agent
    /// nothing about the flag that would serve it.
    async fn call_tool(
        &self,
        request: rmcp::model::CallToolRequestParams,
        context: rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> Result<rmcp::model::CallToolResponse, ErrorData> {
        if let Some(refusal) = self.context.capabilities.refusal(&request.name) {
            return Ok(rmcp::model::CallToolResponse::Complete(
                CallToolResult::structured_error(json!({
                    "code": refusal.code,
                    "message": refusal.message,
                    "details": refusal.details,
                })),
            ));
        }
        if let Some(spec) = registry::spec(&request.name)
            && (!self.families.contains(spec.family) || !spec.callers.allows(CallerKind::Person))
        {
            return Ok(rmcp::model::CallToolResponse::Complete(
                CallToolResult::structured_error(json!({
                    "code": "tool_not_available",
                    "message": format!("{} is not available on this Koru host", request.name),
                    "details": { "tool": request.name },
                })),
            ));
        }
        if let Some(refusal) = self.toolsets.refusal(&request.name) {
            tracing::warn!(
                tool = %request.name,
                toolsets = %self.toolsets,
                "tool call refused: its toolset is off"
            );
            return Ok(rmcp::model::CallToolResponse::Complete(refusal));
        }
        if registry::is_mini_app(&request.name) {
            let result = self.mini_app_call(
                &request.name,
                Value::Object(request.arguments.unwrap_or_default()),
            );
            return Ok(rmcp::model::CallToolResponse::Complete(result));
        }
        if registry::spec(&request.name).is_some_and(|spec| {
            spec.family == HandlerFamily::BotDomain && spec.callers.allows(CallerKind::Person)
        }) {
            let Some(bot_tools) = self.bot_tools.clone() else {
                return Ok(rmcp::model::CallToolResponse::Complete(
                    CallToolResult::structured_error(json!({
                        "code": "bots_unavailable",
                        "message": "the local Bots service is not connected",
                        "details": { "tool": request.name },
                    })),
                ));
            };
            let tool_name = request.name.to_string();
            let group = Toolset::of(&tool_name).map(Toolset::name).unwrap_or("bots");
            let arguments = Value::Object(request.arguments.unwrap_or_default());
            let mut tool_context = self.context.clone();
            if !self.internal_session {
                let peer_info = context.peer.peer_info();
                let peer_name = peer_info
                    .as_ref()
                    .map(|info| info.client_info.name.as_str());
                tool_context.external_sender = Some(format_external_sender(
                    peer_name,
                    self.client_label.as_deref(),
                ));
            }
            let started = Instant::now();
            tracing::debug!(tool = %tool_name, group, caller = "person", "bot tool started");
            let outcome = tokio::task::spawn_blocking(move || {
                bot_tools.invoke(&tool_context, &tool_name, arguments)
            })
            .await
            .unwrap_or_else(|_| {
                Err(ToolError {
                    code: "internal_error".into(),
                    message: "the Koru Bot tool worker stopped unexpectedly".into(),
                    details: None,
                })
            });
            let elapsed_ms = started.elapsed().as_secs_f64() * 1_000.0;
            let result = match outcome {
                Ok(value @ Value::Object(_)) => {
                    tracing::debug!(
                        tool = %request.name,
                        group,
                        caller = "person",
                        outcome = "ok",
                        elapsed_ms,
                        "bot tool completed"
                    );
                    CallToolResult::structured(value)
                }
                Ok(value) => {
                    tracing::debug!(
                        tool = %request.name,
                        group,
                        caller = "person",
                        outcome = "ok",
                        elapsed_ms,
                        "bot tool completed"
                    );
                    CallToolResult::structured(json!({ "result": value }))
                }
                Err(error) => {
                    tracing::warn!(
                        tool = %request.name,
                        group,
                        caller = "person",
                        outcome = %error.code,
                        elapsed_ms,
                        "bot tool failed"
                    );
                    let mut body = json!({"code": error.code, "message": error.message});
                    if let (Value::Object(object), Some(details)) = (&mut body, error.details) {
                        object.insert("details".into(), details);
                    }
                    CallToolResult::structured_error(body)
                }
            };
            return Ok(rmcp::model::CallToolResponse::Complete(result));
        }
        // A view tool is in no router: it runs as the tool it presents
        // (`apps`), and is served with that tool's toolset.
        if let (Some(runs_as), Some(listed_with)) = (
            apps::executes_as(&request.name),
            apps::listed_with(&request.name),
        ) {
            if let Some(refusal) = self.toolsets.refusal(listed_with) {
                return Ok(rmcp::model::CallToolResponse::Complete(refusal));
            }
            let arguments = Value::Object(request.arguments.unwrap_or_default());
            // A view's wait is held open for seconds: on a blocking thread,
            // so the calls made meanwhile — the saves it is waiting to hear
            // of — are answered beside it. Quiet in the log, because an open
            // view makes one every `WATCH_SECONDS`.
            if runs_as == apps::WATCH_DOCUMENT {
                let (executor, context) = (self.executor.clone(), self.context.clone());
                let waited = tokio::task::spawn_blocking(move || {
                    executor.invoke(&context, apps::WATCH_DOCUMENT, arguments)
                })
                .await
                .unwrap_or_else(|_| {
                    Err(ToolError {
                        code: "internal_error".into(),
                        message: "the Koru backend worker stopped unexpectedly".into(),
                        details: None,
                    })
                });
                let result = match waited {
                    Ok(value) => CallToolResult::structured(value),
                    Err(error) => {
                        tracing::debug!(code = %error.code, "document watch refused");
                        let mut body = json!({"code": error.code, "message": error.message});
                        if let (Value::Object(object), Some(details)) = (&mut body, error.details) {
                            object.insert("details".into(), details);
                        }
                        CallToolResult::structured_error(body)
                    }
                };
                return Ok(rmcp::model::CallToolResponse::Complete(result));
            }
            let result = self.call(runs_as, &arguments);
            return Ok(rmcp::model::CallToolResponse::Complete(apps::present(
                &request.name,
                &arguments,
                result,
            )));
        }
        let call = rmcp::handler::server::tool::ToolCallContext::new(self, request, context);
        self.tool_router.call(call).await
    }

    async fn list_tools(
        &self,
        request: Option<rmcp::model::PaginatedRequestParams>,
        context: rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> Result<rmcp::model::ListToolsResult, ErrorData> {
        let cursor = request.and_then(|request| request.cursor);
        let mut tools = self.tool_router.list_all();
        if koru_features::mini_apps() {
            tools.extend(
                mini_apps::tools()
                    .into_iter()
                    .filter(|tool| self.toolsets.refusal(&tool.name).is_none()),
            );
        }
        // The view tools, each listed while the tool it is listed with is.
        // Kept in the router's order, by name, so the pages stay the same
        // pages.
        tools.extend(apps::app_tools().into_iter().filter(|tool| {
            apps::listed_with(&tool.name).is_some_and(|with| self.toolsets.refusal(with).is_none())
        }));
        if self.families.contains(HandlerFamily::BotDomain) {
            tools.extend(
                bot_tools::rmcp_tools(CallerKind::Person)
                    .into_iter()
                    .filter(|tool| self.toolsets.refusal(&tool.name).is_none()),
            );
        }
        tools.sort_by(|a, b| a.name.cmp(&b.name));
        let page = if self.paged_tools {
            tool_pages::page(tools, cursor.as_deref())
        } else if let Some(cursor) = &cursor {
            Err(ErrorData::invalid_params(
                format!("unknown tools/list cursor {cursor:?}; list again without one"),
                None,
            ))
        } else {
            Ok(tool_pages::Page {
                tools,
                next_cursor: None,
            })
        };
        match &page {
            Ok(page) => tracing::debug!(
                cursor = cursor.as_deref().unwrap_or(""),
                tools = page.tools.len(),
                next_cursor = page.next_cursor.as_deref().unwrap_or(""),
                "tools/list"
            ),
            Err(_) => tracing::warn!(
                cursor = cursor.as_deref().unwrap_or(""),
                "tools/list refused an unknown cursor"
            ),
        }
        let page = page?;
        // What rmcp's generated `list_tools` sends, beside the page.
        let supports_cache_hints = context
            .protocol_version()
            .is_some_and(|version| version >= rmcp::model::ProtocolVersion::V_2026_07_28);
        let mut result = rmcp::model::ListToolsResult::with_all_items(page.tools);
        result.next_cursor = page.next_cursor;
        result.result_type = Some(rmcp::model::ResultType::COMPLETE);
        result.ttl_ms = supports_cache_hints.then_some(0);
        result.cache_scope = supports_cache_hints.then_some(rmcp::model::CacheScope::Public);
        Ok(result)
    }

    fn get_info(&self) -> ServerConfig {
        let mut instructions = String::from(SERVER_INSTRUCTIONS);
        if let Some(note) = self.toolsets.note() {
            instructions.push(' ');
            instructions.push_str(&note);
        }
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_resources()
                .build(),
        )
        .with_instructions(instructions)
    }

    fn list_resources(
        &self,
        _: Option<rmcp::model::PaginatedRequestParams>,
        _: rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> impl Future<Output = Result<ListResourcesResult, ErrorData>> + Send + '_ {
        let mut resources = shared_surface::documentation_resources();
        resources.extend(apps::app_resources());
        std::future::ready(Ok(ListResourcesResult::with_all_items(resources)))
    }

    fn list_resource_templates(
        &self,
        _: Option<rmcp::model::PaginatedRequestParams>,
        _: rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> impl Future<Output = Result<ListResourceTemplatesResult, ErrorData>> + Send + '_ {
        std::future::ready(Ok(ListResourceTemplatesResult::with_all_items(
            shared_surface::documentation_resource_templates(),
        )))
    }

    fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _: rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> impl Future<Output = Result<ReadResourceResponse, ErrorData>> + Send + '_ {
        let started = Instant::now();
        tracing::debug!(uri = %request.uri, "resource read started");
        // A desktop bridge's hosts are never a directory's: the view is
        // declared as it always was (`apps::ViewDeclaration`).
        let result = match apps::read_app_resource(&request.uri, apps::ViewDeclaration::Implicit) {
            Some(view) => Ok(view),
            None => {
                shared_surface::read_with(&request.uri, |answer| self.with_toolsets_note(answer))
            }
        }
        .map(Into::into);
        match &result {
            Ok(_) => tracing::debug!(
                uri = %request.uri,
                elapsed_ms = started.elapsed().as_secs_f64() * 1_000.0,
                "resource read completed"
            ),
            Err(error) => tracing::warn!(
                uri = %request.uri,
                code = error.code.0,
                elapsed_ms = started.elapsed().as_secs_f64() * 1_000.0,
                error = %error.message,
                "resource read failed"
            ),
        }
        std::future::ready(result)
    }

    fn on_initialized(
        &self,
        context: rmcp::service::NotificationContext<rmcp::RoleServer>,
    ) -> impl Future<Output = ()> + Send + '_ {
        if let Some(info) = context.peer.peer_info() {
            tracing::info!(
                client = %info.client_info.name,
                version = %info.client_info.version,
                "client connected"
            );
        } else {
            tracing::info!("client connected");
        }
        std::future::ready(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::{empty_search_result, empty_task_page};
    use rmcp::model::JsonObject;

    struct Fake;
    impl Backend for Fake {
        fn invoke(&self, _: &RequestContext, tool: &str, _: Value) -> Result<Value, ToolError> {
            Ok(json!({"called": tool}))
        }
        fn doctor(&self) -> Result<Value, ToolError> {
            Ok(json!({"ok":true}))
        }
    }

    struct ArrayFake;
    impl Backend for ArrayFake {
        fn invoke(&self, _: &RequestContext, _: &str, _: Value) -> Result<Value, ToolError> {
            Ok(json!([{"id":"one"}]))
        }
        fn doctor(&self) -> Result<Value, ToolError> {
            Ok(json!({"ok":true}))
        }
    }

    #[derive(Default)]
    struct RecordingFake {
        calls: Mutex<Vec<(String, Value)>>,
    }

    impl Backend for RecordingFake {
        fn invoke(
            &self,
            _: &RequestContext,
            tool: &str,
            arguments: Value,
        ) -> Result<Value, ToolError> {
            self.calls
                .lock()
                .unwrap()
                .push((tool.to_owned(), arguments.clone()));
            Ok(match tool {
                "list_workspaces" => json!({
                    "workspaces": [
                        { "id": "11111111-1111-4111-8111-111111111111" },
                        { "id": "22222222-2222-4222-8222-222222222222" },
                    ]
                }),
                "search_documents" => json!({ "arguments": arguments }),
                _ => json!({ "ok": true }),
            })
        }

        fn doctor(&self) -> Result<Value, ToolError> {
            Ok(json!({ "ok": true }))
        }
    }

    #[test]
    fn selected_workspace_authority_is_enforced_before_the_backend() {
        let allowed = StoreWorkspaceId::parse("11111111-1111-4111-8111-111111111111").unwrap();
        let denied = "22222222-2222-4222-8222-222222222222";
        let backend = Arc::new(RecordingFake::default());
        let executor = WorkspaceToolExecutor::new(backend.clone());
        let context =
            RequestContext::selected("local", "koru-ai", [Scope::ReadDocuments], [allowed]);

        let listed = executor
            .invoke(&context, "list_workspaces", json!({}))
            .unwrap();
        assert_eq!(listed["workspaces"].as_array().unwrap().len(), 1);
        assert_eq!(listed["workspaces"][0]["id"], allowed.to_storage());

        let error = executor
            .invoke(
                &context,
                "list_documents",
                json!({ "workspace_id": denied }),
            )
            .unwrap_err();
        assert_eq!(error.code, "permission_denied");
        assert_eq!(backend.calls.lock().unwrap().len(), 1);
    }

    #[test]
    fn missing_scope_is_denied_before_workspace_or_store_access() {
        let workspace = StoreWorkspaceId::new();
        let backend = Arc::new(RecordingFake::default());
        let executor = WorkspaceToolExecutor::new(backend.clone());
        let context =
            RequestContext::selected("local", "koru-ai", std::iter::empty::<Scope>(), [workspace]);

        let error = executor
            .invoke(
                &context,
                "read_document",
                json!({
                    "workspace_id": workspace.to_storage(),
                    "document_id": StoreDocumentId::new().to_storage(),
                }),
            )
            .unwrap_err();
        assert_eq!(error.code, "permission_denied");
        assert!(backend.calls.lock().unwrap().is_empty());
    }

    #[test]
    fn chat_tools_are_available_only_through_the_local_bridge() {
        let backend = Arc::new(RecordingFake::default());
        let executor = WorkspaceToolExecutor::new(backend.clone());
        let selected = RequestContext::selected(
            "local",
            "koru-ai",
            [Scope::ReadDocuments],
            std::iter::empty::<StoreWorkspaceId>(),
        );
        let denied = executor
            .invoke(&selected, "list_chats", json!({}))
            .unwrap_err();
        assert_eq!(denied.code, "permission_denied");
        assert!(backend.calls.lock().unwrap().is_empty());

        let result = executor
            .invoke(&RequestContext::local(), "list_chats", json!({}))
            .unwrap();
        assert_eq!(result, json!({ "ok": true }));
        assert_eq!(backend.calls.lock().unwrap().len(), 1);
    }

    #[test]
    fn selected_search_intersects_scope_and_empty_grants_never_mean_everywhere() {
        let allowed = StoreWorkspaceId::parse("11111111-1111-4111-8111-111111111111").unwrap();
        let denied = "22222222-2222-4222-8222-222222222222";
        let backend = Arc::new(RecordingFake::default());
        let executor = WorkspaceToolExecutor::new(backend.clone());
        let context =
            RequestContext::selected("local", "koru-ai", [Scope::ReadDocuments], [allowed]);

        let result = executor
            .invoke(
                &context,
                "search_documents",
                json!({
                    "query": "roadmap",
                    "workspace_ids": [allowed.to_storage(), denied],
                }),
            )
            .unwrap();
        assert_eq!(
            result["arguments"]["workspace_ids"],
            json!([allowed.to_storage()])
        );

        let no_access = RequestContext::selected(
            "local",
            "koru-ai",
            [Scope::ReadDocuments],
            std::iter::empty::<StoreWorkspaceId>(),
        );
        let empty = executor
            .invoke(
                &no_access,
                "search_documents",
                json!({ "query": "roadmap" }),
            )
            .unwrap();
        assert_eq!(empty, empty_search_result());
        assert_eq!(backend.calls.lock().unwrap().len(), 1);
    }

    #[test]
    fn mutations_require_edit_scope_even_inside_an_allowed_workspace() {
        let workspace = StoreWorkspaceId::new();
        let backend = Arc::new(RecordingFake::default());
        let executor = WorkspaceToolExecutor::new(backend.clone());
        let context =
            RequestContext::selected("local", "koru-ai", [Scope::ReadDocuments], [workspace]);

        let error = executor
            .invoke(
                &context,
                "create_document",
                json!({ "workspace_id": workspace.to_storage(), "title": "Denied" }),
            )
            .unwrap_err();
        assert_eq!(error.code, "permission_denied");
        assert!(backend.calls.lock().unwrap().is_empty());
    }

    #[test]
    fn the_official_sdk_exposes_every_tool() {
        let server = KoruMcp::new(Arc::new(Fake), RequestContext::local());
        let names: std::collections::HashSet<_> = server
            .tool_router
            .list_all()
            .into_iter()
            .map(|tool| tool.name.to_string())
            .collect();
        for expected in [
            "get_documentation",
            "list_workspaces",
            "list_documents",
            "search_documents",
            "list_tasks",
            "list_task_lists",
            "create_task",
            "update_task",
            "delete_task",
            "create_task_list",
            "update_task_list",
            "list_files",
            "search_files",
            "get_file",
            "read_file",
            "read_document",
            "create_document",
            "ensure_file_note",
            "edit_document",
            "create_image_upload",
            "add_image",
            "replace_image",
            "extract_to_document",
            "save_document_version",
            "list_document_versions",
            "compare_document_versions",
            "restore_document_version",
            "list_chats",
            "search_chats",
            "read_chat",
            "list_external_folders",
            "list_external_folder",
            "search_external_files",
            "read_external_file",
            "write_external_file",
            "create_external_folder",
            "rename_external_entry",
            "recycle_external_entry",
        ] {
            assert!(names.contains(expected), "missing MCP tool {expected}");
        }
        assert_eq!(names.len(), 38);
    }

    fn an_arg(key: &str, op: &str, values: &[&str], kinds: &[&str]) -> AttrFilterArg {
        AttrFilterArg {
            key: key.to_owned(),
            op: op.to_owned(),
            values: values.iter().map(|v| (*v).to_owned()).collect(),
            numeric_values: Vec::new(),
            kinds: kinds.iter().map(|k| (*k).to_owned()).collect(),
        }
    }

    /// **A filter that names no kinds is refused, and the refusal says what to
    /// name.** It would match nothing, and an empty page reads as a fact about
    /// the workspace rather than about the question — which is the one failure
    /// an agent cannot debug from the answer it gets.
    #[test]
    fn a_filter_naming_no_kinds_is_refused_with_the_kinds_it_could_name() {
        let error = attribute_filters(&[an_arg("koru.due", "before", &["2026-09-10"], &[])])
            .expect_err("a filter with no kinds asks nothing");
        assert_eq!(error.code, "invalid_request");
        assert!(error.message.contains("koru.due"), "it names the key");
        assert!(
            error.message.contains("datetime_zoned"),
            "and the kinds it could have named: {}",
            error.message
        );
    }

    /// An unknown operator is refused by name, with the set that would work —
    /// rather than being silently read as equality.
    #[test]
    fn an_unknown_operator_is_refused_by_name() {
        let error = attribute_filters(&[an_arg("koru.due", "roughly", &["x"], &["date"])])
            .expect_err("there is no `roughly`");
        assert_eq!(error.code, "invalid_request");
        assert!(error.message.contains("roughly"));
        assert!(error.message.contains("between"), "{}", error.message);
    }

    /// Every operator the documentation offers translates, so the contract and
    /// the code cannot drift apart without this failing.
    #[test]
    fn every_documented_operator_translates() {
        let ops = [
            ("is", AttrOp::Is),
            ("one_of", AttrOp::OneOf),
            ("before", AttrOp::Before),
            ("after", AttrOp::After),
            ("between", AttrOp::Between),
            ("exists", AttrOp::Exists),
            ("missing", AttrOp::Missing),
        ];
        for (token, expected) in ops {
            let filters = attribute_filters(&[an_arg("k", token, &["a", "b"], &["text"])])
                .unwrap_or_else(|e| panic!("{token} should translate: {}", e.message));
            assert_eq!(filters[0].op, expected, "{token}");
        }
    }

    /// The key, the operands and the kinds cross unchanged — a filter is
    /// carried, not interpreted.
    #[test]
    fn a_filter_crosses_the_boundary_unchanged() {
        let filters =
            attribute_filters(&[an_arg("user.effort", "between", &["1", "5"], &["number"])])
                .unwrap();
        assert_eq!(filters.len(), 1);
        assert_eq!(filters[0].key, "user.effort");
        assert_eq!(filters[0].values, ["1", "5"]);
        assert_eq!(filters[0].kinds, ["number"]);
    }

    /// **The worked example from the documentation is executed here**, so an
    /// example that stops being true fails the build instead of misleading a
    /// model that trusted it: a due window naming both temporal kinds is one
    /// filter, not two, because two would be ANDed and no value is both a
    /// calendar day and an instant.
    #[test]
    fn the_documented_due_window_is_one_filter_naming_both_kinds() {
        let filters = attribute_filters(&[AttrFilterArg {
            key: "koru.due".to_owned(),
            op: "before".to_owned(),
            values: vec!["2026-09-10".to_owned()],
            numeric_values: vec!["1789000000000".to_owned()],
            kinds: vec!["date".to_owned(), "datetime_zoned".to_owned()],
        }])
        .unwrap();
        assert_eq!(filters.len(), 1, "one filter, so the kinds are an OR");
        assert_eq!(filters[0].kinds.len(), 2);
        assert_eq!(
            filters[0].values,
            ["2026-09-10"],
            "the calendar half compares as ISO text"
        );
        assert_eq!(
            filters[0].numeric_values,
            ["1789000000000"],
            "and the instant half needs its own bound, or it drops out"
        );
    }

    /// Every tool has a display title and explicit safety hints: every tool
    /// publishes `readOnlyHint`, `destructiveHint` and `openWorldHint` as
    /// booleans, which OpenAI's app directory refuses a submission without.
    /// A read-only tool's `destructiveHint` is `false` and it publishes no
    /// `idempotentHint`, which MCP defines as meaningful only when
    /// `readOnlyHint` is false. A tool that overwrites, removes or restores
    /// over content is destructive, even though history keeps what it
    /// replaced. No tool publishes an `outputSchema` (ADR-433-compacttools).
    #[test]
    fn every_tool_publishes_a_title_and_safety_hints_and_no_output_schema() {
        let server = KoruMcp::new(Arc::new(Fake), RequestContext::local());
        let read_only = [
            "get_documentation",
            "list_workspaces",
            "list_documents",
            "search_documents",
            "list_tasks",
            "list_task_lists",
            "list_files",
            "search_files",
            "get_file",
            "read_file",
            "list_external_folders",
            "list_external_folder",
            "search_external_files",
            "read_external_file",
            "read_document",
            "list_document_versions",
            "compare_document_versions",
            "list_chats",
            "search_chats",
            "read_chat",
        ];
        let destructive = [
            "edit_document",
            "extract_to_document",
            "replace_image",
            "restore_document_version",
            "update_task",
            "delete_task",
            // Saving over a file replaces its text; the Recycle Bin takes an
            // item out of its folder.
            "write_external_file",
            "recycle_external_entry",
        ];
        let non_idempotent = [
            "add_image",
            "create_image_upload",
            "replace_image",
            "create_document",
            "create_task",
            "extract_to_document",
            "save_document_version",
            // Each of the four answers differently the second time: the name
            // is taken, the fingerprint is spent, the item is gone.
            "write_external_file",
            "create_external_folder",
            "rename_external_entry",
            "recycle_external_entry",
        ];

        for tool in server.tool_router.list_all() {
            let name = tool.name.as_ref();
            assert!(tool.title.is_some(), "{name} has no display title");
            assert!(
                tool.output_schema.is_none(),
                "{name} publishes an output schema"
            );
            let annotations = tool
                .annotations
                .as_ref()
                .unwrap_or_else(|| panic!("{name} has no annotations"));
            assert_eq!(annotations.title, None, "{name} repeats its title");
            assert_eq!(annotations.open_world_hint, Some(false), "{name}");
            if read_only.contains(&name) {
                assert_eq!(annotations.read_only_hint, Some(true), "{name}");
                assert_eq!(annotations.destructive_hint, Some(false), "{name}");
                assert_eq!(annotations.idempotent_hint, None, "{name}");
            } else {
                assert_eq!(annotations.read_only_hint, Some(false), "{name}");
                assert_eq!(
                    annotations.destructive_hint,
                    Some(destructive.contains(&name)),
                    "{name} destructive hint"
                );
                assert_eq!(
                    annotations.idempotent_hint,
                    Some(!non_idempotent.contains(&name)),
                    "{name} idempotency hint"
                );
            }
        }

        // The provider-neutral catalog reads the same hints the same way.
        for tool in workspace_tool_catalog() {
            let name = tool.name.as_str();
            assert_eq!(tool.safety.read_only, read_only.contains(&name), "{name}");
            assert_eq!(
                tool.safety.destructive,
                destructive.contains(&name),
                "{name} destructive"
            );
            assert_eq!(
                tool.safety.idempotent,
                !non_idempotent.contains(&name),
                "{name} idempotent"
            );
            assert!(!tool.safety.open_world, "{name}");
        }
    }

    /// The bytes the `tools/list` reply may take with every toolset on,
    /// newline excluded. Grok CLI 1.0.34 can lose an 8,192-byte chunk of any
    /// longer line (ADR-433-compacttools); 23 typed tools cannot fit under
    /// that. Until 2026-11-02 this was one number, last raised to 20,500 for
    /// `set_callout_look` (ADR-468-callout; 20,375 bytes measured, 20,491 at
    /// the split). It is now the sum of each toolset's budget and the reply's
    /// envelope (`toolsets::BUDGETS`), so growth is decided per toolset.
    const TOOLS_LIST_BUDGET: usize = toolsets::total_budget();

    /// What crosses the wire is compact: no prose inside a schema except the
    /// generated union summaries, no `$ref`, `$defs`, `$schema`, `title` or
    /// integer width, no output schema, and the whole reply within its budget.
    /// Driven through the real `tools/list` path, because an earlier test read
    /// the router field and passed while the handler served a freshly rebuilt
    /// router.
    #[tokio::test]
    async fn the_published_tool_list_is_compact_and_within_its_budget() {
        use rmcp::ServiceExt;

        fn keywords(value: &Value, parent_is_properties: bool, out: &mut Vec<String>) {
            match value {
                Value::Object(map) => {
                    for (key, child) in map {
                        if !parent_is_properties {
                            out.push(key.clone());
                        }
                        keywords(child, key == "properties" && !parent_is_properties, out);
                    }
                }
                Value::Array(items) => items.iter().for_each(|item| keywords(item, false, out)),
                _ => {}
            }
        }

        // The whole list in one reply: the budget is on the complete supervised
        // M3 list (every toolset on), whether or not it is then served in pages.
        let (server_transport, client_transport) = tokio::io::duplex(128 * 1024);
        let server = KoruMcp::new(Arc::new(Fake), RequestContext::local())
            .with_families(HandlerFamilies::local_mcp_with_bots())
            .with_paged_tools(false);
        let server_task = tokio::spawn(async move { server.serve(server_transport).await });
        let client = ().serve(client_transport).await.expect("MCP initialize handshake");
        let listed = client
            .peer()
            .list_tools(None)
            .await
            .expect("tools/list over stdio");
        server_task.abort();

        // The router's 38 (eight of them for folders on disk), three view
        // tools, three live mini-app tools, and eight Person Bot-domain tools
        // (routines: 1, memory: 2, bots: 5).
        assert_eq!(listed.tools.len(), 52);
        assert!(listed.next_cursor.is_none(), "one page when paging is off");
        let line = serde_json::to_string(&json!({"jsonrpc": "2.0", "id": 2, "result": &listed}))
            .expect("reply JSON");
        println!("tools/list with every toolset on: {} bytes", line.len());
        assert!(
            line.len() < TOOLS_LIST_BUDGET,
            "tools/list is {} bytes, over its {TOOLS_LIST_BUDGET}-byte budget",
            line.len()
        );
        for tool in &listed.tools {
            assert!(tool.output_schema.is_none(), "{}", tool.name);
            // The view and mini-app tools too: OpenAI's app directory needs
            // all three hints, as booleans, on every listed tool.
            let hints = tool.annotations.clone().unwrap_or_default();
            assert!(
                hints.read_only_hint.is_some()
                    && hints.destructive_hint.is_some()
                    && hints.open_world_hint.is_some(),
                "{} lacks a safety hint",
                tool.name
            );
            let schema = Value::Object(tool.input_schema.as_ref().clone());
            let mut found = Vec::new();
            keywords(&schema, false, &mut found);
            // The native mini-app catalog keeps its local `$defs`: inlined,
            // `create_task_document_app` alone outgrows one page of the
            // paged list (MCP.md, What `tools/list` publishes).
            let mini_app = crate::mini_apps::NAMES.contains(&tool.name.as_ref());
            for banned in ["$ref", "$defs", "$schema", "title"] {
                if mini_app && matches!(banned, "$ref" | "$defs") {
                    continue;
                }
                assert!(
                    !found.iter().any(|k| k == banned),
                    "{} publishes {banned}",
                    tool.name
                );
            }
            let mut numeric_formats = Vec::new();
            numeric_format(&schema, &mut numeric_formats);
            assert!(
                numeric_formats.is_empty(),
                "{} publishes a Rust integer width as a format: {numeric_formats:?}",
                tool.name
            );
        }
    }

    /// A `format` on an integer or number schema: schemars writes the Rust
    /// width there (`uint`, `int64`), which is not a JSON Schema format a
    /// strict client knows. A string's `format` (`uuid`) is a real one.
    fn numeric_format(value: &Value, out: &mut Vec<String>) {
        match value {
            Value::Object(map) => {
                let numeric = |t: &Value| matches!(t.as_str(), Some("integer" | "number"));
                let is_numeric = map.get("type").is_some_and(|t| {
                    numeric(t) || t.as_array().is_some_and(|many| many.iter().any(numeric))
                });
                if is_numeric && let Some(Value::String(format)) = map.get("format") {
                    out.push(format.clone());
                }
                map.values().for_each(|child| numeric_format(child, out));
            }
            Value::Array(items) => items.iter().for_each(|item| numeric_format(item, out)),
            _ => {}
        }
    }

    /// Serve a bridge over an in-memory transport and hand back a client.
    async fn paged_client(
        paged: bool,
    ) -> (
        rmcp::service::RunningService<rmcp::RoleClient, ()>,
        tokio::task::JoinHandle<()>,
    ) {
        use rmcp::ServiceExt;
        let (server_transport, client_transport) = tokio::io::duplex(64 * 1024);
        let server = KoruMcp::new(Arc::new(Fake), RequestContext::local()).with_paged_tools(paged);
        let server_task = tokio::spawn(async move {
            if let Ok(running) = server.serve(server_transport).await {
                let _ = running.waiting().await;
            }
        });
        let client = ().serve(client_transport).await.expect("MCP initialize handshake");
        (client, server_task)
    }

    async fn list_page(
        client: &rmcp::service::RunningService<rmcp::RoleClient, ()>,
        cursor: Option<String>,
    ) -> Result<rmcp::model::ListToolsResult, rmcp::ServiceError> {
        client
            .peer()
            .list_tools(Some(
                rmcp::model::PaginatedRequestParams::default().with_cursor(cursor),
            ))
            .await
    }

    /// Paged, every tool appears on exactly one page, each page's response
    /// line fits under Grok's 8,192-byte read with room to spare, and the
    /// router's order is kept.
    #[tokio::test]
    async fn paged_tools_list_every_tool_exactly_once_in_lines_under_the_page_budget() {
        let (client, server_task) = paged_client(true).await;
        let mut seen = Vec::new();
        let mut cursor = None;
        let mut pages = 0;
        loop {
            let page = list_page(&client, cursor.clone()).await.expect("a page");
            pages += 1;
            let line =
                serde_json::to_string(&json!({"jsonrpc": "2.0", "id": 1_000_000, "result": &page}))
                    .expect("reply JSON");
            assert!(
                line.len() < tool_pages::PAGE_BYTES,
                "page {pages} is {} bytes",
                line.len()
            );
            seen.extend(page.tools.into_iter().map(|tool| tool.name.to_string()));
            match page.next_cursor {
                Some(next) => cursor = Some(next),
                None => break,
            }
        }
        server_task.abort();

        assert!(pages > 1, "21 compacted tools do not fit one page");
        // The router's tools and the view tools (`apps`), by name.
        let mut expected: Vec<String> = KoruMcp::new(Arc::new(Fake), RequestContext::local())
            .tool_router
            .list_all()
            .into_iter()
            .chain(apps::app_tools())
            .chain(mini_apps::tools())
            .map(|tool| tool.name.to_string())
            .collect();
        expected.sort();
        assert_eq!(expected.len(), 44);
        assert_eq!(seen, expected, "each tool once, in the router's order");
    }

    /// A cursor is the same on every call and from every bridge serving this
    /// build, so a client that pages across a reconnect lands where it meant.
    #[tokio::test]
    async fn a_tools_list_cursor_is_stable_across_calls_and_servers() {
        let (first, first_task) = paged_client(true).await;
        let (second, second_task) = paged_client(true).await;
        let a = list_page(&first, None).await.unwrap().next_cursor;
        let b = list_page(&first, None).await.unwrap().next_cursor;
        let c = list_page(&second, None).await.unwrap().next_cursor;
        assert!(a.is_some());
        assert_eq!(a, b);
        assert_eq!(a, c);
        // A cursor from one bridge serves the same page on the other.
        let on_first = list_page(&first, a.clone()).await.unwrap();
        let on_second = list_page(&second, a).await.unwrap();
        let names = |page: &rmcp::model::ListToolsResult| {
            page.tools
                .iter()
                .map(|t| t.name.to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&on_first), names(&on_second));
        first_task.abort();
        second_task.abort();
    }

    /// A cursor this bridge never handed out is an MCP `invalid_params`
    /// error, paged or not — never a silent page one.
    #[tokio::test]
    async fn an_unknown_tools_list_cursor_is_an_invalid_params_error() {
        for paged in [true, false] {
            let (client, server_task) = paged_client(paged).await;
            for cursor in [
                "",
                "1",
                "koru-tools:no_such_tool",
                "koru-tools:compare_document_versions",
            ] {
                let error = list_page(&client, Some(cursor.into()))
                    .await
                    .expect_err(&format!("{cursor:?} was accepted (paged={paged})"));
                match error {
                    rmcp::ServiceError::McpError(data) => assert_eq!(
                        data.code,
                        rmcp::model::ErrorCode::INVALID_PARAMS,
                        "{cursor:?}"
                    ),
                    other => panic!("{cursor:?}: {other:?}"),
                }
            }
            server_task.abort();
        }
    }

    /// A bridge started with `--toolsets docs` lists core's and docs' tools
    /// only, refuses a tasks tool by its toolset and the flag that serves it,
    /// and says which toolsets are on in its instructions and its contents —
    /// while a bridge started without the flag says nothing new.
    #[tokio::test]
    async fn a_narrowed_bridge_lists_refuses_and_explains_by_toolset() {
        use rmcp::ServiceExt;

        let (server_transport, client_transport) = tokio::io::duplex(64 * 1024);
        let server = KoruMcp::new(Arc::new(Fake), RequestContext::local())
            .with_toolsets(Toolsets::parse("docs").expect("docs"));
        let server_task = tokio::spawn(async move {
            if let Ok(running) = server.serve(server_transport).await {
                let _ = running.waiting().await;
            }
        });
        let client = ().serve(client_transport).await.expect("MCP initialize handshake");

        let listed: HashSet<String> = client
            .peer()
            .list_all_tools()
            .await
            .expect("tools/list")
            .into_iter()
            .map(|tool| tool.name.to_string())
            .collect();
        // `docs` is on, so the view tool that runs as its `read_document` is
        // listed with it (`apps`).
        let expected: HashSet<String> = [Toolset::Core, Toolset::Docs]
            .into_iter()
            .flat_map(|set| set.tools().iter().map(|tool| tool.to_string()))
            .chain([
                apps::SHOW_DOCUMENT.to_string(),
                apps::READ_IMAGE.to_string(),
                apps::WATCH_DOCUMENT.to_string(),
            ])
            .collect();
        assert_eq!(listed, expected);

        // A tool result the agent reads, not a protocol error: the call
        // succeeds at the JSON-RPC level and the result is marked an error.
        let refused = client
            .peer()
            .call_tool(rmcp::model::CallToolRequestParams::new("list_tasks"))
            .await
            .expect("a refusal is a tool result, not a JSON-RPC error");
        assert_eq!(refused.is_error, Some(true), "{refused:?}");
        let error = refused.structured_content.as_ref().expect("the error");
        assert_eq!(error["code"], "toolset_disabled");
        let message = error["message"].as_str().unwrap_or_default();
        assert!(message.contains("tasks toolset"), "{message}");
        assert!(message.contains("--toolsets docs,tasks"), "{message}");
        assert_eq!(error["details"]["toolsets_flag"], "docs,tasks");
        // A name that is no tool at all is still the router's own answer.
        assert!(
            client
                .peer()
                .call_tool(rmcp::model::CallToolRequestParams::new("no_such_tool"))
                .await
                .is_err(),
            "an unknown tool is not a toolset question"
        );

        let instructions = client
            .peer()
            .peer_info()
            .and_then(|info| info.instructions.clone())
            .unwrap_or_default();
        assert!(
            instructions.starts_with(SERVER_INSTRUCTIONS)
                && instructions.contains("toolsets core, docs"),
            "{instructions}"
        );

        let contents = client
            .peer()
            .call_tool(
                rmcp::model::CallToolRequestParams::new("get_documentation").with_arguments(
                    serde_json::from_value(json!({ "uri": MODEL_RESOURCE_URI }))
                        .expect("arguments object"),
                ),
            )
            .await
            .expect("contents on a docs bridge");
        let text = contents
            .structured_content
            .as_ref()
            .and_then(|value| value["text"].as_str())
            .unwrap_or_default();
        assert!(text.contains("toolsets core, docs"), "{text}");
        let essentials = client
            .peer()
            .call_tool(rmcp::model::CallToolRequestParams::new("get_documentation"))
            .await
            .expect("essentials on a docs bridge");
        let text = essentials
            .structured_content
            .as_ref()
            .and_then(|value| value["text"].as_str())
            .unwrap_or_default();
        assert!(!text.contains("This bridge serves"), "essentials unchanged");
        client.cancel().await.expect("close MCP client");
        server_task.abort();

        let (every, every_task) = paged_client(false).await;
        assert_eq!(
            every
                .peer()
                .peer_info()
                .and_then(|info| info.instructions.clone())
                .as_deref(),
            Some(SERVER_INSTRUCTIONS),
            "no flag, no note"
        );
        every_task.abort();
    }

    /// Hosts read the shared catalog, not `tools/list`: paging never hides
    /// a tool.
    #[test]
    fn koru_ai_catalog_sees_every_tool_whether_or_not_the_bridge_pages() {
        let names: HashSet<String> = workspace_tool_catalog()
            .into_iter()
            .map(|tool| tool.name)
            .collect();
        assert_eq!(names.len(), 38);
        let routed: HashSet<String> = KoruMcp::new(Arc::new(Fake), RequestContext::local())
            .tool_router
            .list_all()
            .into_iter()
            .map(|tool| tool.name.to_string())
            .collect();
        assert_eq!(names, routed);
    }

    /// Compaction loses no parameter: every property name and every tag or
    /// enum value the Rust request types generate is still published.
    #[test]
    fn compaction_keeps_every_parameter_name_and_value() {
        fn names(value: &Value, parent_is_properties: bool, out: &mut HashSet<String>) {
            match value {
                Value::Object(map) => {
                    for (key, child) in map {
                        if parent_is_properties {
                            out.insert(format!("property {key}"));
                        } else if key == "const" || key == "enum" {
                            let values = child
                                .as_array()
                                .cloned()
                                .unwrap_or_else(|| vec![child.clone()]);
                            for value in values {
                                out.insert(format!("value {value}"));
                            }
                        }
                        names(child, key == "properties" && !parent_is_properties, out);
                    }
                }
                Value::Array(items) => items.iter().for_each(|item| names(item, false, out)),
                _ => {}
            }
        }
        fn resolve(value: &Value, defs: &JsonObject) -> Value {
            match value {
                Value::Object(map) => {
                    if let Some(name) = map
                        .get("$ref")
                        .and_then(Value::as_str)
                        .and_then(|r| r.strip_prefix("#/$defs/"))
                    {
                        return resolve(&defs[name], defs);
                    }
                    Value::Object(
                        map.iter()
                            .filter(|(key, _)| *key != "$defs")
                            .map(|(key, child)| (key.clone(), resolve(child, defs)))
                            .collect(),
                    )
                }
                Value::Array(items) => {
                    Value::Array(items.iter().map(|item| resolve(item, defs)).collect())
                }
                other => other.clone(),
            }
        }

        let published: HashMap<String, Arc<JsonObject>> =
            KoruMcp::new(Arc::new(Fake), RequestContext::local())
                .tool_router
                .list_all()
                .into_iter()
                .map(|tool| (tool.name.to_string(), tool.input_schema))
                .collect();
        for tool in KoruMcp::tool_router().list_all() {
            let defs = tool
                .input_schema
                .get("$defs")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            let mut before = HashSet::new();
            names(
                &resolve(&Value::Object(tool.input_schema.as_ref().clone()), &defs),
                false,
                &mut before,
            );
            let mut after = HashSet::new();
            names(
                &Value::Object(published[tool.name.as_ref()].as_ref().clone()),
                false,
                &mut after,
            );
            let lost: Vec<_> = before.difference(&after).collect();
            assert!(lost.is_empty(), "{} lost {lost:?}", tool.name);
        }
    }

    #[test]
    fn every_published_tool_is_named_in_the_model_contract() {
        let server = KoruMcp::new(Arc::new(Fake), RequestContext::local());
        let guide = read_model_document().expect("canonical MCP guide");
        for tool in server.tool_router.list_all() {
            assert!(
                guide.contains(&format!("`{}`", tool.name)),
                "crates/koru-mcp-server/MCP.md must name the public tool {}",
                tool.name
            );
        }
    }

    /// The contract teaches diagrams where an agent writing content looks: a
    /// Diagrams section that names the language which makes a block one, and
    /// every status a read can carry, so a client reading `diagram` finds each
    /// value it may branch on explained.
    #[test]
    fn the_model_contract_explains_every_diagram_status() {
        let guide = read_model_document().expect("canonical MCP guide");
        let start = guide
            .find("## Diagrams")
            .expect("crates/koru-mcp-server/MCP.md must have a Diagrams section");
        let section = &guide[start..];
        assert!(section.contains("`\"mermaid\"`"), "the language is named");
        assert!(section.contains("`diagram`"), "the field is named");
        for status in [
            "draws",
            "not_parsed",
            "kind_not_drawn",
            "too_large",
            "empty",
        ] {
            assert!(
                section.contains(&format!("`{status}`")),
                "crates/koru-mcp-server/MCP.md must explain the diagram status `{status}`"
            );
        }
    }

    #[test]
    fn heading_slugs_fold_the_way_a_reader_types_them() {
        assert_eq!(
            heading_slug("Preconditions, history, and durability"),
            "preconditions-history-and-durability"
        );
        assert_eq!(
            heading_slug("`#tag` inside the text"),
            "tag-inside-the-text"
        );
        assert_eq!(
            heading_slug("What `tools/list` publishes"),
            "what-toolslist-publishes"
        );
        assert_eq!(
            heading_slug("  Creating A Complete  Document "),
            "creating-a-complete-document"
        );
        assert_eq!(
            heading_slug("creating-a-complete-document"),
            "creating-a-complete-document"
        );
    }

    #[test]
    fn a_section_runs_to_the_next_heading_of_its_level_and_skips_fenced_hashes() {
        let markdown = "# Title\n\nintro\n\n## One\n\nbody\n\n```jsonc\n## not a heading\n```\n\n### One A\n\nchild\n\n## Two\n\nother\n";
        let one = section_of(markdown, "one").unwrap();
        assert!(one.starts_with("## One\n"), "{one}");
        assert!(
            one.contains("## not a heading"),
            "a fenced line is content: {one}"
        );
        assert!(
            one.contains("### One A"),
            "a ### child belongs to its ##: {one}"
        );
        assert!(!one.contains("## Two"), "{one}");
        assert_eq!(section_of(markdown, "one-a").unwrap(), "### One A\n\nchild");
        assert_eq!(section_of(markdown, "two").unwrap(), "## Two\n\nother");
        assert!(section_of(markdown, "three").is_none());
        assert!(
            section_of(markdown, "title").is_none(),
            "the # title is not a section"
        );
        assert_eq!(section_slugs(markdown), ["one", "two"]);
    }

    #[test]
    fn a_summary_is_the_first_sentence_of_the_first_paragraph_in_plain_text() {
        let markdown = "## One\n\n**Bold** words and a [link](../x.md#y) end here. Then `a.b` more.\n\n## Two\n\n- `koru.due` is a list item, e.g. this one. Next.\n\n### Two A\n\nchild\n\n## Three\n\n`add_image` does it in one call:\n\n```\ncode\n```\n";
        let entries = table_of_contents(markdown);
        let summaries: Vec<&str> = entries.iter().map(|e| e.summary.as_str()).collect();
        assert_eq!(
            summaries,
            [
                "Bold words and a link end here.",
                "`koru.due` is a list item, e.g. this one.",
                "`add_image` does it in one call",
            ]
        );
        assert_eq!(entries[1].subsections, ["two-a"]);
        assert_eq!(entries[0].title, "One");

        let long = format!("## Long\n\n{} end.\n", "word ".repeat(100));
        let summary = &table_of_contents(&long)[0].summary;
        assert!(summary.ends_with('…'), "{summary}");
        assert!(summary.chars().count() <= SUMMARY_CHARS + 1, "{summary}");
    }

    /// What a Claude Code session hit on 2026-11-02: `koru://docs/model` with
    /// no section answered the whole contract, about 84 KB and 33k tokens once
    /// wrapped as JSON, which the agent spilled to a file it then could not
    /// read back (its reader stops at 25k tokens). Every documentation answer
    /// now fits in a budget well under that, and none is the whole file.
    #[test]
    fn the_contract_is_served_in_pieces_and_the_model_uri_answers_its_contents() {
        /// What any one documentation answer may take, serialized: about 6k
        /// tokens.
        const ANSWER_BUDGET: usize = 24_000;
        let guide = read_model_document().unwrap();

        let contents = documentation(MODEL_RESOURCE_URI, None).unwrap();
        assert_eq!(contents["section"], Value::Null);
        let text = contents["text"].as_str().unwrap();
        assert!(
            text.contains("koru://docs/model/<slug>") && text.contains("\"section\""),
            "the contents say how to fetch a section: {text}"
        );
        let listed: Vec<&str> = contents["sections"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["slug"].as_str().unwrap())
            .collect();
        assert_eq!(listed, section_slugs(&guide), "every ## section, in order");
        for entry in contents["sections"].as_array().unwrap() {
            let slug = entry["slug"].as_str().unwrap();
            assert!(text.contains(&format!("`{slug}`")), "{slug} in the text");
            let summary = entry["summary"].as_str().unwrap();
            assert!(
                !summary.is_empty() && summary.chars().count() <= SUMMARY_CHARS + 1,
                "{slug}: {summary:?}"
            );
            assert!(entry["tokens"].as_u64().unwrap() > 0, "{slug}");
        }

        // Every answer: the contents, the essentials, each section and each
        // subsection it lists.
        let mut answers = vec![
            ("contents".to_owned(), contents.clone()),
            (
                "essentials".to_owned(),
                documentation(ESSENTIALS_RESOURCE_URI, None).unwrap(),
            ),
        ];
        for entry in contents["sections"].as_array().unwrap() {
            let slugs = std::iter::once(&entry["slug"])
                .chain(entry["subsections"].as_array().unwrap())
                .map(|slug| slug.as_str().unwrap().to_owned());
            for slug in slugs {
                let answer = documentation(MODEL_RESOURCE_URI, Some(&slug)).unwrap();
                answers.push((slug, answer));
            }
        }
        for (name, answer) in &answers {
            let bytes = serde_json::to_string(answer).unwrap().len();
            assert!(
                bytes < ANSWER_BUDGET,
                "{name} is {bytes} bytes as JSON, over {ANSWER_BUDGET}"
            );
            let text = answer["text"].as_str().unwrap();
            assert!(
                text.len() * 2 < guide.len() && !text.contains("# MCP semantics"),
                "{name} answers the whole contract"
            );
        }

        // The resource form and the tool's defaults reach the same answers.
        assert_eq!(
            documentation("koru://docs/model/Diagrams", None).unwrap()["text"],
            documentation(MODEL_RESOURCE_URI, Some("diagrams")).unwrap()["text"]
        );
        assert_eq!(
            documentation("koru://docs/model/tasks", Some("searching"))
                .unwrap_err()
                .code,
            "invalid_request"
        );
        assert_eq!(
            documentation("koru://docs/model/no-such-thing", None)
                .unwrap_err()
                .code,
            "documentation_section_not_found"
        );
        let request = |value: Value| from::<DocumentationRequest>(value).unwrap();
        assert_eq!(request(json!({})).uri(), ESSENTIALS_RESOURCE_URI);
        assert_eq!(
            request(json!({"section": "tasks"})).uri(),
            MODEL_RESOURCE_URI
        );
        assert_eq!(
            request(json!({"uri": MODEL_RESOURCE_URI})).uri(),
            MODEL_RESOURCE_URI
        );
    }

    #[test]
    fn the_essentials_are_one_section_of_the_contract_and_the_tool_answers_them_as_text() {
        let essentials = documentation(ESSENTIALS_RESOURCE_URI, None).unwrap();
        let text = essentials["text"].as_str().unwrap();
        assert!(text.starts_with("## Essentials\n"), "{}", &text[..40]);
        assert!(!text.contains("## Keeping this contract current"));
        assert!(
            text.len() < 12_000,
            "the short form stays short: {} bytes",
            text.len()
        );
        assert_eq!(essentials["section"], Value::Null);
        let guide = read_model_document().unwrap();
        // section_of joins logical lines with LF; a Windows checkout may
        // contain CRLF. Compare the same text independent of checkout EOLs.
        assert!(
            guide.replace("\r\n", "\n").contains(text),
            "the short form is the contract's own"
        );

        let section =
            documentation(MODEL_RESOURCE_URI, Some("Creating a complete document")).unwrap();
        assert_eq!(section["section"], "creating-a-complete-document");
        let body = section["text"].as_str().unwrap();
        assert!(body.starts_with("## Creating a complete document"));
        assert!(!body.contains("## Inline objects"));

        let missing = documentation(MODEL_RESOURCE_URI, Some("no such thing")).unwrap_err();
        assert_eq!(missing.code, "documentation_section_not_found");
        let sections = missing.details.unwrap()["sections"].clone();
        assert!(
            sections
                .as_array()
                .unwrap()
                .iter()
                .any(|s| s == "essentials"),
            "{sections}"
        );
        assert!(
            sections.as_array().unwrap().iter().any(|s| s == "tasks"),
            "{sections}"
        );
        assert_eq!(
            documentation(ESSENTIALS_RESOURCE_URI, Some("tasks"))
                .unwrap_err()
                .code,
            "invalid_request"
        );
        assert_eq!(
            documentation("koru://docs/other", None).unwrap_err().code,
            "documentation_not_found"
        );
        verify_model_documentation().expect("the shipped contract has its essentials");

        // Through the tool: the markdown is the text block, readable as
        // written, and the structured copy keeps the published shape.
        let server = KoruMcp::new(Arc::new(Fake), RequestContext::local());
        let result = server.get_documentation(Parameters(DocumentationRequest {
            uri: None,
            section: None,
        }));
        assert_eq!(result.is_error, Some(false));
        let shown = result.content[0]
            .as_text()
            .expect("a text block")
            .text
            .as_str();
        assert!(shown.starts_with("## Essentials\n"), "{}", &shown[..40]);
        assert_eq!(
            result.structured_content.as_ref().unwrap()["uri"],
            ESSENTIALS_RESOURCE_URI
        );
    }

    #[test]
    fn tool_results_have_text_and_structured_content() {
        let server = KoruMcp::new(Arc::new(Fake), RequestContext::local());
        let result = server.list_workspaces();
        assert!(result.structured_content.is_some());
        assert!(!result.content.is_empty());
        assert_eq!(result.is_error, Some(false));
    }

    #[test]
    fn structured_content_is_always_an_object_for_strict_mcp_clients() {
        let server = KoruMcp::new(Arc::new(ArrayFake), RequestContext::local());
        let result = server.list_workspaces();

        assert_eq!(
            result.structured_content,
            Some(json!({"result":[{"id":"one"}]}))
        );
    }

    #[test]
    fn edit_arguments_reject_unknown_ordering_fields() {
        let error = serde_json::from_value::<EditDocumentRequest>(json!({
            "workspace_id":"00000000-0000-4000-8000-000000000001",
            "document_id":"00000000-0000-4000-8000-000000000002",
            "base_revision":"00",
            "operations":[{
                "op":"insert",
                "node_id":"00000000-0000-4000-8000-000000000003",
                "parent_id":"00000000-0000-4000-8000-000000000004",
                "ordinal":2,
                "kind":"paragraph",
                "text":"hello"
            }]
        }))
        .expect_err("ordinal must not be silently discarded");

        assert!(error.to_string().contains("unknown field `ordinal`"));
        assert!(error.to_string().contains("after_node_id"));
    }

    #[test]
    fn insert_and_move_require_an_explicit_parent() {
        for operation in [
            json!({
                "op":"insert",
                "node_id":"00000000-0000-4000-8000-000000000003",
                "kind":"paragraph",
                "text":"hello"
            }),
            json!({
                "op":"move",
                "node_id":"00000000-0000-4000-8000-000000000003",
                "expected":"hello"
            }),
        ] {
            let error = serde_json::from_value::<EditDocumentRequest>(json!({
                "workspace_id":"00000000-0000-4000-8000-000000000001",
                "document_id":"00000000-0000-4000-8000-000000000002",
                "base_revision":"00",
                "operations":[operation]
            }))
            .expect_err("root-level document content must be impossible");

            assert!(error.to_string().contains("missing field `parent_id`"));
        }
    }

    /// A description that sends an agent to the contract names sections that
    /// exist, so moving detail out of a description and into
    /// `get_documentation` cannot leave a slug that answers nothing.
    #[test]
    fn every_section_a_tool_description_names_exists() {
        let mut named = Vec::new();
        for tool in KoruMcp::tool_router().list_all() {
            let description = tool.description.as_deref().unwrap_or_default();
            for (at, marker) in description.match_indices("get_documentation section") {
                let rest = &description[at + marker.len()..];
                let list = rest.strip_prefix('s').unwrap_or(rest);
                let list = list.split('.').next().unwrap_or_default();
                for slug in list.split(',').map(str::trim) {
                    assert!(
                        documentation(MODEL_RESOURCE_URI, Some(slug)).is_ok(),
                        "{} names the section {slug:?}, which the contract does not have",
                        tool.name
                    );
                    named.push(slug.to_owned());
                }
            }
        }
        assert!(
            named.iter().any(|slug| slug == "attributes-and-tags"),
            "{named:?}"
        );
    }

    #[test]
    fn edit_tool_schema_explains_parent_and_stable_sibling_ordering() {
        let server = KoruMcp::new(Arc::new(Fake), RequestContext::local());
        let tool = server
            .tool_router
            .list_all()
            .into_iter()
            .find(|tool| tool.name == "edit_document")
            .expect("edit_document tool");
        let schema = serde_json::to_value(&tool.input_schema).expect("JSON schema");
        let encoded = serde_json::to_string(&schema).expect("schema text");
        let description = tool.description.as_deref().expect("a description");

        // The safety wording lives in the tool's description, condensed; the
        // schema carries which fields each op requires, generated from it.
        for phrase in [
            "Read koru://docs/essentials before the first mutation",
            "expected, its exact current text",
            "on stale_node or a mismatch, reread and retry",
            "never the absolute CRDT root",
            "numeric ordinals are unsupported",
            "UTF-8 byte offset",
        ] {
            assert!(description.contains(phrase), "missing {phrase:?}");
        }
        // node_id is optional: the server mints it when it is left out
        // (`local_ids`). The optional fields' order follows the JSON map in
        // use, as below, so only which ones are optional is pinned.
        let insert = encoded
            .split("insert(")
            .nth(1)
            .and_then(|rest| rest.split(')').next())
            .expect("insert's summary");
        assert!(insert.starts_with("parent_id, kind, text, "), "{insert}");
        assert!(
            insert.contains(" node_id?") && insert.contains("after_node_id?"),
            "{insert}"
        );
        assert!(encoded.contains("insert_inline"));
        // A new operation is published with its fields, optional ones marked.
        // Their order follows the JSON map in use, which is sorted when this
        // crate is built alone and in declaration order when another crate in
        // the same build keeps insertion order, so only the shape is pinned.
        let summary = encoded
            .split("set_callout_look(")
            .nth(1)
            .and_then(|rest| rest.split(')').next())
            .expect("a published set_callout_look summary");
        assert!(summary.starts_with("node_id, expected, "), "{summary}");
        assert!(
            summary.contains("icon?") && summary.contains("color?"),
            "{summary}"
        );
        assert!(
            !encoded.contains("$ref"),
            "operation variants must be inline"
        );
        for kind in [
            "task",
            "paragraph",
            "quote",
            "listblock",
            "table",
            "code",
            "divider",
            "callout",
        ] {
            assert!(encoded.contains(&format!("\"{kind}\"")), "missing {kind}");
        }
        assert!(
            !encoded.contains("\"contact\""),
            "a contact is not a body block this surface inserts (ADR-471)"
        );
    }

    #[test]
    fn create_schema_inlines_only_meaningful_initial_operations() {
        let server = KoruMcp::new(Arc::new(Fake), RequestContext::local());
        let tool = server
            .tool_router
            .list_all()
            .into_iter()
            .find(|tool| tool.name == "create_document")
            .expect("create_document tool");
        let schema = serde_json::to_value(&tool.input_schema).expect("JSON schema");
        let encoded = serde_json::to_string(&schema).expect("schema text");

        assert!(!encoded.contains("$ref"), "seed variants must be inline");
        for operation in [
            "insert",
            "insert_inline",
            "set_done",
            "set_language",
            "set_mark",
            "set_callout_look",
        ] {
            assert!(
                encoded.contains(&format!("\"{operation}\"")),
                "missing seed operation {operation}"
            );
        }
        for operation in ["replace_text", "move", "remove"] {
            assert!(
                !encoded.contains(&format!("\"{operation}\"")),
                "nonsensical seed operation {operation} was published"
            );
        }
    }

    #[test]
    fn create_retry_identity_uses_semantics_not_uuid_spelling_or_the_key() {
        let workspace_id = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
        let root = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
        let paragraph = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";
        let make = |upper: bool, explicit_kind: bool, key: &str, title: &str| {
            let spell = |value: &str| {
                if upper {
                    value.to_uppercase()
                } else {
                    value.to_owned()
                }
            };
            CreateDocumentRequest {
                workspace_id: spell(workspace_id),
                title: title.to_owned(),
                kind: explicit_kind.then(|| "page".to_owned()),
                parent_document_id: None,
                idempotency_key: Some(key.to_owned()),
                root_node_id: Some(spell(root)),
                initial_operations: Some(vec![InitialOperation::Insert {
                    node_id: Some(spell(paragraph)),
                    parent_id: spell(root),
                    after_node_id: None,
                    kind: InsertKind::Paragraph,
                    text: "same body".into(),
                }]),
            }
        };
        let workspace = workspace(workspace_id).unwrap();
        let first = create_request_hash(
            &make(false, false, "11111111-1111-4111-8111-111111111111", "Same"),
            workspace,
        )
        .unwrap();
        let replay = create_request_hash(
            &make(true, true, "22222222-2222-4222-8222-222222222222", "Same"),
            workspace,
        )
        .unwrap();
        let changed = create_request_hash(
            &make(
                false,
                false,
                "11111111-1111-4111-8111-111111111111",
                "Changed",
            ),
            workspace,
        )
        .unwrap();

        assert_eq!(first, replay);
        assert_ne!(first, changed);

        // **Where a document goes is part of what was asked for.** Two creates
        // differing only in their parent are two documents, so a retry key
        // reused across them has to be a conflict rather than a replay that
        // hands back a document nested somewhere else. And the parent is an id,
        // so its spelling is normalised like every other.
        let parent = "dddddddd-dddd-4ddd-8ddd-dddddddddddd";
        let mut nested = make(false, false, "11111111-1111-4111-8111-111111111111", "Same");
        nested.parent_document_id = Some(parent.to_owned());
        let nested_hash = create_request_hash(&nested, workspace).unwrap();
        assert_ne!(first, nested_hash);
        nested.parent_document_id = Some(parent.to_uppercase());
        assert_eq!(
            nested_hash,
            create_request_hash(&nested, workspace).unwrap()
        );
    }

    #[test]
    fn initial_operations_build_exact_order_without_a_default_paragraph() {
        let mut doc = WorkspaceDoc::create(CoreWorkspaceId::new(), "test").unwrap();
        let root = NodeId::new();
        let mut root_value = Node::document("Seeded").unwrap();
        root_value.id = root;
        doc.insert(Parent::Root, root_value).unwrap();
        let first = NodeId::new();
        let second = NodeId::new();
        let context = InlineContext {
            profile: CoreProfileId::new(),
            workspace: CoreWorkspaceId::new(),
            documents: HashMap::new(),
            files: HashMap::new(),
            attrs: AttrContext::default(),
        };

        apply_initial_ops(
            &mut doc,
            root,
            &[
                InitialOperation::Insert {
                    node_id: Some(first.to_storage()),
                    parent_id: root.to_storage(),
                    after_node_id: None,
                    kind: InsertKind::Paragraph,
                    text: "One".into(),
                },
                InitialOperation::Insert {
                    node_id: Some(second.to_storage()),
                    parent_id: root.to_storage(),
                    after_node_id: Some(first.to_storage()),
                    kind: InsertKind::Paragraph,
                    text: "Two".into(),
                },
            ],
            &context,
        )
        .unwrap();

        assert_eq!(
            doc.children(Parent::Node(root)).unwrap(),
            vec![first, second]
        );
        assert_eq!(doc.walk_all().unwrap().len(), 3);
    }

    #[test]
    fn initial_operations_reject_empty_batches_and_forward_references() {
        let mut doc = WorkspaceDoc::create(CoreWorkspaceId::new(), "test").unwrap();
        let root = doc
            .insert(Parent::Root, Node::document("Seeded").unwrap())
            .unwrap();
        let context = InlineContext {
            profile: CoreProfileId::new(),
            workspace: CoreWorkspaceId::new(),
            documents: HashMap::new(),
            files: HashMap::new(),
            attrs: AttrContext::default(),
        };
        assert!(apply_initial_ops(&mut doc, root, &[], &context).is_err());

        let error = apply_initial_ops(
            &mut doc,
            root,
            &[InitialOperation::Insert {
                node_id: Some(NodeId::new().to_storage()),
                parent_id: NodeId::new().to_storage(),
                after_node_id: None,
                kind: InsertKind::Paragraph,
                text: "orphan".into(),
            }],
            &context,
        )
        .expect_err("parent must already exist in the seed batch");
        assert!(error.message.contains("earlier insert"));
    }

    #[test]
    fn moving_forward_uses_the_post_removal_sibling_coordinate() {
        let mut doc = WorkspaceDoc::create(CoreWorkspaceId::new(), "test").unwrap();
        let root = doc
            .insert(Parent::Root, Node::document("Source").unwrap())
            .unwrap();
        let a = doc
            .insert(Parent::Node(root), Node::paragraph("A").unwrap())
            .unwrap();
        let b = doc
            .insert(Parent::Node(root), Node::paragraph("B").unwrap())
            .unwrap();
        let c = doc
            .insert(Parent::Node(root), Node::paragraph("C").unwrap())
            .unwrap();
        let context = InlineContext {
            profile: CoreProfileId::new(),
            workspace: CoreWorkspaceId::new(),
            documents: HashMap::new(),
            files: HashMap::new(),
            attrs: AttrContext::default(),
        };

        apply_ops(
            &mut doc,
            &[EditOperation::Move {
                node_id: a.to_storage(),
                expected: "A".into(),
                parent_id: root.to_storage(),
                after_node_id: Some(c.to_storage()),
            }],
            &context,
        )
        .unwrap();

        assert_eq!(doc.children(Parent::Node(root)).unwrap(), vec![b, c, a]);
    }

    /// One `insert` of kind `callout` still makes a one-line callout: the
    /// box under the asked-for id, with the text as a first paragraph inside
    /// it, read back as a container with no text and one child.
    #[test]
    fn insert_callout_with_text_makes_a_box_with_one_paragraph_inside() {
        let mut doc = WorkspaceDoc::create(CoreWorkspaceId::new(), "test").unwrap();
        let root = doc
            .insert(Parent::Root, Node::document("Boxes").unwrap())
            .unwrap();
        let context = InlineContext {
            profile: CoreProfileId::new(),
            workspace: CoreWorkspaceId::new(),
            documents: HashMap::new(),
            files: HashMap::new(),
            attrs: AttrContext::default(),
        };
        let box_id = NodeId::new();
        let empty_id = NodeId::new();

        apply_ops(
            &mut doc,
            &[
                EditOperation::Insert {
                    node_id: Some(box_id.to_storage()),
                    parent_id: root.to_storage(),
                    after_node_id: None,
                    kind: InsertKind::Callout,
                    text: "Mind the gap".into(),
                },
                EditOperation::Insert {
                    node_id: Some(empty_id.to_storage()),
                    parent_id: root.to_storage(),
                    after_node_id: Some(box_id.to_storage()),
                    kind: InsertKind::Callout,
                    text: String::new(),
                },
            ],
            &context,
        )
        .unwrap();

        assert_eq!(
            doc.children(Parent::Node(root)).unwrap(),
            vec![box_id, empty_id]
        );
        let callout = doc.read(box_id).unwrap();
        assert_eq!(callout.kind, Kind::Callout);
        assert_eq!(callout.content.as_text(), Some(""));
        let lines = doc.children(Parent::Node(box_id)).unwrap();
        assert_eq!(lines.len(), 1, "one paragraph inside the box");
        let line = doc.read(lines[0]).unwrap();
        assert_eq!(line.kind, Kind::Paragraph);
        assert_eq!(line.content.as_text(), Some("Mind the gap"));
        assert_eq!(doc.parent(lines[0]).unwrap(), Parent::Node(box_id));

        // What a client reads back: the box's kind and look are on the box.
        let read = node_json(&callout, Parent::Node(root), 0, 1, &[]);
        assert_eq!(read["kind"], "callout");
        assert!(read["metadata"]["icon"].is_null());
        assert!(read["metadata"]["colour"].is_null());
        assert_eq!(read["content"]["text"], "");

        // An empty text is just the box.
        assert!(doc.children(Parent::Node(empty_id)).unwrap().is_empty());
        assert_eq!(doc.read(empty_id).unwrap().kind, Kind::Callout);
    }

    #[test]
    fn set_language_labels_a_code_block_and_null_restores_auto() {
        let mut doc = WorkspaceDoc::create(CoreWorkspaceId::new(), "test").unwrap();
        let root = doc
            .insert(Parent::Root, Node::document("Code").unwrap())
            .unwrap();
        let block = doc
            .insert(Parent::Node(root), Node::code("fn main() {}").unwrap())
            .unwrap();
        let context = InlineContext {
            profile: CoreProfileId::new(),
            workspace: CoreWorkspaceId::new(),
            documents: HashMap::new(),
            files: HashMap::new(),
            attrs: AttrContext::default(),
        };

        apply_ops(
            &mut doc,
            &[EditOperation::SetLanguage {
                node_id: block.to_storage(),
                expected: "fn main() {}".into(),
                language: Some("rust".into()),
            }],
            &context,
        )
        .unwrap();
        assert_eq!(
            doc.read(block).unwrap().meta.language.as_deref(),
            Some("rust")
        );

        // `null` is Auto: stored as absence, so an older reader is unchanged.
        apply_ops(
            &mut doc,
            &[EditOperation::SetLanguage {
                node_id: block.to_storage(),
                expected: "fn main() {}".into(),
                language: None,
            }],
            &context,
        )
        .unwrap();
        assert_eq!(doc.read(block).unwrap().meta.language, None);
    }

    #[test]
    fn set_mark_formats_a_byte_range_and_a_read_reports_it_in_the_runs() {
        let mut doc = WorkspaceDoc::create(CoreWorkspaceId::new(), "test").unwrap();
        let root = doc
            .insert(Parent::Root, Node::document("Marks").unwrap())
            .unwrap();
        let line = doc
            .insert(
                Parent::Node(root),
                Node::new(Kind::Paragraph, Content::text("Hello wörld")).unwrap(),
            )
            .unwrap();
        let context = InlineContext {
            profile: CoreProfileId::new(),
            workspace: CoreWorkspaceId::new(),
            documents: HashMap::new(),
            files: HashMap::new(),
            attrs: AttrContext::default(),
        };
        let mark = |start_utf8, end_utf8, mark, on| EditOperation::SetMark {
            node_id: line.to_storage(),
            expected: "Hello wörld".into(),
            start_utf8,
            end_utf8,
            mark,
            on,
        };

        // "wörld" is bytes 6..12: the ö is two bytes.
        apply_ops(&mut doc, &[mark(6, 12, MarkName::Bold, true)], &context).unwrap();
        apply_ops(&mut doc, &[mark(0, 5, MarkName::Code, true)], &context).unwrap();
        let runs = doc.runs(line).unwrap();
        let bold: Vec<_> = runs
            .iter()
            .filter(|run| run.bold)
            .map(|run| run.text.as_str())
            .collect();
        let code: Vec<_> = runs
            .iter()
            .filter(|run| run.code)
            .map(|run| run.text.as_str())
            .collect();
        assert_eq!(bold, ["wörld"]);
        assert_eq!(code, ["Hello"]);
        let projected: Vec<_> = runs.iter().map(run_json).collect();
        assert!(
            projected
                .iter()
                .any(|run| run["bold"] == true && run["text"] == "wörld"),
            "{projected:?}"
        );

        // Off again, and the text is untouched throughout.
        apply_ops(&mut doc, &[mark(6, 12, MarkName::Bold, false)], &context).unwrap();
        assert!(doc.runs(line).unwrap().iter().all(|run| !run.bold));
        assert_eq!(
            doc.read(line).unwrap().content.as_text(),
            Some("Hello wörld")
        );

        // An empty range, a range past the end and one inside the ö are
        // refused rather than quietly writing nothing.
        for (start, end) in [(3, 3), (5, 2), (0, 99), (6, 8)] {
            let error = apply_ops(
                &mut doc,
                &[mark(start, end, MarkName::Italic, true)],
                &context,
            )
            .expect_err("refused");
            assert_eq!(
                error.code, "invalid_request",
                "{start}..{end}: {}",
                error.message
            );
        }

        // The precondition is the same one every edit carries.
        let stale = EditOperation::SetMark {
            node_id: line.to_storage(),
            expected: "Hello world".into(),
            start_utf8: 0,
            end_utf8: 5,
            mark: MarkName::Underline,
            on: true,
        };
        let error = apply_ops(&mut doc, &[stale], &context).expect_err("stale expected");
        assert_eq!(error.code, "precondition_failed");
    }

    #[test]
    fn set_heading_and_set_highlight_round_trip_and_refuse_a_misspelling() {
        let mut doc = WorkspaceDoc::create(CoreWorkspaceId::new(), "test").unwrap();
        let root = doc
            .insert(Parent::Root, Node::document("Headings").unwrap())
            .unwrap();
        let line = doc
            .insert(
                Parent::Node(root),
                Node::new(Kind::Paragraph, Content::text("It lived, she said")).unwrap(),
            )
            .unwrap();
        let context = InlineContext {
            profile: CoreProfileId::new(),
            workspace: CoreWorkspaceId::new(),
            documents: HashMap::new(),
            files: HashMap::new(),
            attrs: AttrContext::default(),
        };
        let heading_id = NodeId::new();
        apply_ops(
            &mut doc,
            &[
                EditOperation::Insert {
                    node_id: Some(heading_id.to_storage()),
                    parent_id: root.to_storage(),
                    after_node_id: None,
                    kind: InsertKind::Paragraph,
                    text: "The library".into(),
                },
                EditOperation::SetHeading {
                    node_id: heading_id.to_storage(),
                    expected: "The library".into(),
                    heading: Some(2),
                },
                EditOperation::SetMark {
                    node_id: line.to_storage(),
                    expected: "It lived, she said".into(),
                    start_utf8: 0,
                    end_utf8: 8,
                    mark: MarkName::Italic,
                    on: true,
                },
                EditOperation::SetHighlight {
                    node_id: line.to_storage(),
                    expected: "It lived, she said".into(),
                    start_utf8: 0,
                    end_utf8: 8,
                    highlight: Some("blue".into()),
                },
            ],
            &context,
        )
        .unwrap();

        assert_eq!(
            doc.read(heading_id).unwrap().meta.heading,
            Some(Heading::H2)
        );
        let projected = node_json(
            &doc.read(heading_id).unwrap(),
            Parent::Node(root),
            0,
            1,
            &[],
        );
        assert_eq!(projected["metadata"]["heading"], 2);
        let spoken = doc.runs(line).unwrap();
        let marked = spoken.iter().find(|run| run.text == "It lived").unwrap();
        assert!(marked.italic);
        assert_eq!(marked.style.highlight.as_deref(), Some("blue"));
        let run = run_json(marked);
        assert_eq!(run["highlight"], "blue");
        assert_eq!(run["italic"], true);

        apply_ops(
            &mut doc,
            &[
                EditOperation::SetHeading {
                    node_id: heading_id.to_storage(),
                    expected: "The library".into(),
                    heading: None,
                },
                EditOperation::SetHighlight {
                    node_id: line.to_storage(),
                    expected: "It lived, she said".into(),
                    start_utf8: 0,
                    end_utf8: 8,
                    highlight: None,
                },
            ],
            &context,
        )
        .unwrap();
        assert_eq!(doc.read(heading_id).unwrap().meta.heading, None);
        assert!(
            doc.runs(line)
                .unwrap()
                .iter()
                .all(|run| run.style.highlight.is_none())
        );
        // The italic set_mark wrote is a different mark and stays.
        assert!(doc.runs(line).unwrap().iter().any(|run| run.italic));

        for heading in [Some(0), Some(7)] {
            let error = apply_ops(
                &mut doc,
                &[EditOperation::SetHeading {
                    node_id: heading_id.to_storage(),
                    expected: "The library".into(),
                    heading,
                }],
                &context,
            )
            .expect_err("refused");
            assert_eq!(error.code, "invalid_request");
        }
        for highlight in [Some("orange".into()), Some("Yellow".into())] {
            let error = apply_ops(
                &mut doc,
                &[EditOperation::SetHighlight {
                    node_id: line.to_storage(),
                    expected: "It lived, she said".into(),
                    start_utf8: 0,
                    end_utf8: 8,
                    highlight,
                }],
                &context,
            )
            .expect_err("refused");
            assert_eq!(error.code, "invalid_request");
        }
        let error = apply_ops(
            &mut doc,
            &[EditOperation::SetHighlight {
                node_id: line.to_storage(),
                expected: "It lived, she said".into(),
                start_utf8: 0,
                end_utf8: 0,
                highlight: Some("pink".into()),
            }],
            &context,
        )
        .expect_err("empty range");
        assert_eq!(error.code, "invalid_request");
    }

    #[test]
    fn a_seed_can_format_the_block_it_just_inserted_and_nothing_else() {
        let context = InlineContext {
            profile: CoreProfileId::new(),
            workspace: CoreWorkspaceId::new(),
            documents: HashMap::new(),
            files: HashMap::new(),
            attrs: AttrContext::default(),
        };
        let first = NodeId::new();
        let seed = |node_id: NodeId| InitialOperation::SetMark {
            node_id: node_id.to_storage(),
            expected: "Bold start".into(),
            start_utf8: 0,
            end_utf8: 4,
            mark: MarkName::Bold,
            on: true,
        };
        let insert = |root: NodeId| InitialOperation::Insert {
            node_id: Some(first.to_storage()),
            parent_id: root.to_storage(),
            after_node_id: None,
            kind: InsertKind::Paragraph,
            text: "Bold start".into(),
        };

        let mut doc = WorkspaceDoc::create(CoreWorkspaceId::new(), "test").unwrap();
        let root = doc
            .insert(Parent::Root, Node::document("Seeded").unwrap())
            .unwrap();
        apply_initial_ops(&mut doc, root, &[insert(root), seed(first)], &context)
            .expect("a mark on an earlier insert is legal");
        let bold: Vec<_> = doc
            .runs(first)
            .unwrap()
            .into_iter()
            .filter(|run| run.bold)
            .map(|run| run.text)
            .collect();
        assert_eq!(bold, ["Bold"]);

        let mut other = WorkspaceDoc::create(CoreWorkspaceId::new(), "test").unwrap();
        let root = other
            .insert(Parent::Root, Node::document("Seeded").unwrap())
            .unwrap();
        let error = apply_initial_ops(
            &mut other,
            root,
            &[insert(root), seed(NodeId::new())],
            &context,
        )
        .expect_err("a mark on a node the seed did not insert");
        assert!(
            error.message.contains("earlier insert"),
            "{}",
            error.message
        );
    }

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        image::RgbaImage::new(width, height)
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Png,
            )
            .expect("a png encodes");
        bytes
    }

    #[test]
    fn an_image_is_known_by_its_header_and_nothing_else_is_taken() {
        let sniffed = sniff_image(&png(3, 2)).expect("a png");
        assert_eq!(
            (sniffed.mime, sniffed.width, sniffed.height),
            ("image/png", 3, 2)
        );
        let mut jpeg = Vec::new();
        image::RgbImage::new(4, 5)
            .write_to(
                &mut std::io::Cursor::new(&mut jpeg),
                image::ImageFormat::Jpeg,
            )
            .unwrap();
        assert_eq!(sniff_image(&jpeg).unwrap().mime, "image/jpeg");

        for (what, bytes) in [
            ("nothing", Vec::new()),
            (
                "text",
                b"<svg xmlns='http://www.w3.org/2000/svg'/>".to_vec(),
            ),
            ("a script", b"#!/bin/sh\nrm -rf /\n".to_vec()),
            ("a cut-off png", png(8, 8)[..20].to_vec()),
        ] {
            let error = sniff_image(&bytes)
                .err()
                .unwrap_or_else(|| panic!("{what} was taken"));
            assert_eq!(error.code, "invalid_request", "{what}: {}", error.message);
        }
        let big = vec![0u8; MAX_IMAGE_BYTES + 1];
        assert!(sniff_image(&big).err().unwrap().message.contains("at most"));
    }

    #[test]
    fn an_image_block_lands_after_the_sibling_it_names_and_a_read_reports_its_blob() {
        let mut doc = WorkspaceDoc::create(CoreWorkspaceId::new(), "test").unwrap();
        let root = doc
            .insert(Parent::Root, Node::document("Story").unwrap())
            .unwrap();
        let first = doc
            .insert(
                Parent::Node(root),
                Node::new(Kind::Paragraph, Content::text("First")).unwrap(),
            )
            .unwrap();
        let second = doc
            .insert(
                Parent::Node(root),
                Node::new(Kind::Paragraph, Content::text("Second")).unwrap(),
            )
            .unwrap();
        let context = InlineContext {
            profile: CoreProfileId::new(),
            workspace: CoreWorkspaceId::new(),
            documents: HashMap::new(),
            files: HashMap::new(),
            attrs: AttrContext::default(),
        };
        let image = NodeId::new();
        apply_ops(
            &mut doc,
            &[EditOperation::InsertImage {
                node_id: image.to_storage(),
                parent_id: root.to_storage(),
                after_node_id: Some(first.to_storage()),
                hash: "b3:0123abcd".into(),
                mime: "image/png".into(),
                width: 640,
                height: 480,
                caption: None,
            }],
            &context,
        )
        .unwrap();

        let order = doc.children(Parent::Node(root)).unwrap();
        assert_eq!(
            order,
            [first, image, second],
            "after the first, before the second"
        );
        let node = doc.read(image).unwrap();
        assert_eq!(node.kind, Kind::Image);
        let projected = node_json(&node, Parent::Node(root), 1, 1, &[]);
        assert_eq!(projected["content"]["type"], "blob");
        assert_eq!(projected["content"]["hash"], "b3:0123abcd");
        assert_eq!(projected["content"]["mime"], "image/png");
        assert_eq!(projected["content"]["width"], 640);
        assert_eq!(projected["content"]["height"], 480);

        // First means first, and a parent that is not in the document is refused.
        let top = NodeId::new();
        apply_ops(
            &mut doc,
            &[EditOperation::InsertImage {
                node_id: top.to_storage(),
                parent_id: root.to_storage(),
                after_node_id: None,
                hash: "b3:0123abcd".into(),
                mime: "image/png".into(),
                width: 1,
                height: 1,
                caption: None,
            }],
            &context,
        )
        .unwrap();
        assert_eq!(doc.children(Parent::Node(root)).unwrap()[0], top);
    }

    #[test]
    fn the_published_vocabulary_cannot_send_an_image_hash_and_the_tool_takes_bytes() {
        let server = KoruMcp::new(Arc::new(Fake), RequestContext::local());
        let tools = server.tool_router.list_all();
        let edit = tools
            .iter()
            .find(|tool| tool.name == "edit_document")
            .unwrap();
        let encoded = serde_json::to_string(&edit.input_schema).unwrap();
        assert!(
            !encoded.contains("insert_image"),
            "the internal operation is not published"
        );
        let add = tools
            .iter()
            .find(|tool| tool.name == "add_image")
            .expect("add_image");
        let schema = serde_json::to_string(&add.input_schema).unwrap();
        for field in [
            "upload_id",
            "base_revision",
            "node_id",
            "parent_id",
            "after_node_id",
            "caption",
        ] {
            assert!(schema.contains(field), "{field}");
        }
        assert!(
            !schema.contains("data_base64"),
            "bytes do not ride in the tool"
        );
        assert!(!schema.contains("\"hash\""), "a caller never sends a hash");
    }

    #[test]
    fn set_align_centres_a_block_and_start_restores_the_default() {
        let mut doc = WorkspaceDoc::create(CoreWorkspaceId::new(), "test").unwrap();
        let root = doc
            .insert(Parent::Root, Node::document("Poem").unwrap())
            .unwrap();
        let line = doc
            .insert(
                Parent::Node(root),
                Node::new(Kind::Paragraph, Content::text("Moon")).unwrap(),
            )
            .unwrap();
        let context = InlineContext {
            profile: CoreProfileId::new(),
            workspace: CoreWorkspaceId::new(),
            documents: HashMap::new(),
            files: HashMap::new(),
            attrs: AttrContext::default(),
        };
        let align = |align| EditOperation::SetAlign {
            node_id: line.to_storage(),
            expected: "Moon".into(),
            align,
        };

        apply_ops(&mut doc, &[align(AlignName::Center)], &context).unwrap();
        assert_eq!(
            doc.read(line).unwrap().meta.align,
            Some(koru_core::node::Align::Center)
        );
        apply_ops(&mut doc, &[align(AlignName::End)], &context).unwrap();
        assert_eq!(
            doc.read(line).unwrap().meta.align,
            Some(koru_core::node::Align::End)
        );
        apply_ops(&mut doc, &[align(AlignName::Start)], &context).unwrap();
        assert_eq!(
            doc.read(line).unwrap().meta.align,
            None,
            "start is the default, stored as no value"
        );

        // The precondition every edit carries.
        let stale = EditOperation::SetAlign {
            node_id: line.to_storage(),
            expected: "Sun".into(),
            align: AlignName::Center,
        };
        assert_eq!(
            apply_ops(&mut doc, &[stale], &context).unwrap_err().code,
            "precondition_failed"
        );
    }

    #[test]
    fn an_image_can_be_aligned_without_a_text_to_compare() {
        let mut doc = WorkspaceDoc::create(CoreWorkspaceId::new(), "test").unwrap();
        let root = doc
            .insert(Parent::Root, Node::document("Pictures").unwrap())
            .unwrap();
        let picture = doc
            .insert(
                Parent::Node(root),
                Node::image(
                    koru_core::BlobHash::new("b3", "0123abcd"),
                    "image/png",
                    Some(10),
                    Some(10),
                )
                .unwrap(),
            )
            .unwrap();
        let context = InlineContext {
            profile: CoreProfileId::new(),
            workspace: CoreWorkspaceId::new(),
            documents: HashMap::new(),
            files: HashMap::new(),
            attrs: AttrContext::default(),
        };
        apply_ops(
            &mut doc,
            &[EditOperation::SetAlign {
                node_id: picture.to_storage(),
                expected: String::new(),
                align: AlignName::Center,
            }],
            &context,
        )
        .unwrap();
        assert_eq!(
            doc.read(picture).unwrap().meta.align,
            Some(koru_core::node::Align::Center)
        );
    }

    #[test]
    fn an_image_block_can_be_removed_and_moved_without_a_text_to_compare() {
        let mut doc = WorkspaceDoc::create(CoreWorkspaceId::new(), "test").unwrap();
        let root = doc
            .insert(Parent::Root, Node::document("Pictures").unwrap())
            .unwrap();
        let first = doc
            .insert(
                Parent::Node(root),
                Node::new(Kind::Paragraph, Content::text("Caption")).unwrap(),
            )
            .unwrap();
        let picture = doc
            .insert(
                Parent::Node(root),
                Node::image(
                    koru_core::BlobHash::new("b3", "0123abcd"),
                    "image/png",
                    Some(10),
                    Some(10),
                )
                .unwrap(),
            )
            .unwrap();
        let context = InlineContext {
            profile: CoreProfileId::new(),
            workspace: CoreWorkspaceId::new(),
            documents: HashMap::new(),
            files: HashMap::new(),
            attrs: AttrContext::default(),
        };
        apply_ops(
            &mut doc,
            &[EditOperation::Move {
                node_id: picture.to_storage(),
                expected: String::new(),
                parent_id: root.to_storage(),
                after_node_id: None,
            }],
            &context,
        )
        .unwrap();
        apply_ops(
            &mut doc,
            &[EditOperation::Remove {
                node_id: picture.to_storage(),
                expected: String::new(),
            }],
            &context,
        )
        .unwrap();
        assert!(doc.read(picture).is_err(), "the image is gone");
        assert!(doc.read(first).is_ok(), "and its neighbour is not");

        // A text block still carries its precondition.
        let stale = EditOperation::Remove {
            node_id: first.to_storage(),
            expected: "Old".into(),
        };
        assert_eq!(
            apply_ops(&mut doc, &[stale], &context).unwrap_err().code,
            "precondition_failed"
        );
    }

    #[test]
    fn an_image_can_be_completed_and_redated_and_cannot_be_made_a_task() {
        let mut doc = WorkspaceDoc::create(CoreWorkspaceId::new(), "test").unwrap();
        let root = doc
            .insert(Parent::Root, Node::document("Pictures").unwrap())
            .unwrap();
        let picture = doc
            .insert(
                Parent::Node(root),
                Node::image(
                    koru_core::BlobHash::new("b3", "0123abcd"),
                    "image/png",
                    Some(10),
                    Some(10),
                )
                .unwrap(),
            )
            .unwrap();
        let context = InlineContext {
            profile: CoreProfileId::new(),
            workspace: CoreWorkspaceId::new(),
            documents: HashMap::new(),
            files: HashMap::new(),
            attrs: AttrContext::default(),
        };
        let due = |day: &str| EditOperation::SetAttribute {
            node_id: picture.to_storage(),
            expected: String::new(),
            key: "koru.due".into(),
            value: AttributeValue::Date { value: day.into() },
        };
        let refused = apply_ops(&mut doc, &[due("2026-08-30")], &context).unwrap_err();
        assert_eq!(refused.code, "invalid_request");
        assert!(
            refused.message.contains("cannot be made a task"),
            "{}",
            refused.message
        );
        assert!(!koru_core::tasks::is_task_node(&doc, picture).unwrap());

        koru_core::tasks::set_due(
            &mut doc,
            picture,
            koru_core::time::Temporal::Date(DateOnly::parse("2026-08-30").unwrap()),
        )
        .unwrap();
        apply_ops(&mut doc, &[due("2026-09-01")], &context).unwrap();
        assert_eq!(
            published_value(&doc, picture, "koru.due"),
            Some(json!({"type":"date", "value":"2026-09-01"}))
        );
        apply_ops(
            &mut doc,
            &[EditOperation::SetDone {
                node_id: picture.to_storage(),
                expected: String::new(),
                done: true,
            }],
            &context,
        )
        .unwrap();
        assert_eq!(
            koru_core::tasks::TaskFields::of(&doc.read(picture).unwrap()).lifecycle,
            koru_core::attributes::Lifecycle::Completed
        );
    }

    #[test]
    fn a_damaged_image_is_refused_even_when_its_header_reads() {
        let mut gradient = image::RgbImage::new(64, 64);
        for (x, y, pixel) in gradient.enumerate_pixels_mut() {
            *pixel = image::Rgb([(x * 4) as u8, (y * 4) as u8, ((x + y) * 2) as u8]);
        }
        let mut png = Vec::new();
        image::DynamicImage::ImageRgb8(gradient)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        assert!(sniff_image(&png).is_ok(), "the whole image is accepted");

        // One byte wrong in the middle of the pixel data: the header, and so
        // the size, still read.
        let mut flipped = png.clone();
        let middle = flipped.len() / 2;
        flipped[middle] ^= 0xFF;
        let error = sniff_image(&flipped).unwrap_err();
        assert!(error.message.contains("damaged"), "{}", error.message);

        // Cut short: the same.
        let truncated = &png[..png.len() * 2 / 3];
        assert!(
            sniff_image(truncated)
                .unwrap_err()
                .message
                .contains("damaged")
        );
    }

    #[test]
    fn a_web_link_is_a_link_pill_and_only_a_safe_address_is_one() {
        let attr = link_attr("https://koru.do/docs?a=1#top", Some("Koru docs")).unwrap();
        assert_eq!(attr.role, "link");
        assert_eq!(attr.label.as_deref(), Some("Koru docs"));
        assert!(matches!(
            &attr.value,
            AttrValue::Url(url) if url == "https://koru.do/docs?a=1#top"
        ));
        assert_eq!(
            link_attr("MAILTO:someone@example.com", None).unwrap().label,
            None
        );
        // The scheme is an allowlist.
        for bad in [
            "javascript:alert(1)",
            "file:///C:/Windows/win.ini",
            "data:text/html,<script>",
            "ftp://example.com",
            "example.com",
            "",
            "https://exa mple.com",
            "https://example.com/\nsecond",
        ] {
            assert!(link_attr(bad, None).is_err(), "{bad:?} must be refused");
        }
        let long = format!("https://example.com/{}", "a".repeat(MAX_LINK_URL));
        assert!(link_attr(&long, None).is_err());
        assert!(link_attr("https://example.com", Some(&"x".repeat(MAX_LINK_LABEL + 1))).is_err());
    }

    #[test]
    fn insert_inline_puts_a_link_pill_into_the_text_and_a_read_reports_it() {
        let mut doc = WorkspaceDoc::create(CoreWorkspaceId::new(), "test").unwrap();
        let root = doc
            .insert(Parent::Root, Node::document("Links").unwrap())
            .unwrap();
        let line = doc
            .insert(
                Parent::Node(root),
                Node::new(Kind::Paragraph, Content::text("See ")).unwrap(),
            )
            .unwrap();
        let context = InlineContext {
            profile: CoreProfileId::new(),
            workspace: CoreWorkspaceId::new(),
            documents: HashMap::new(),
            files: HashMap::new(),
            attrs: AttrContext::default(),
        };
        apply_ops(
            &mut doc,
            &[EditOperation::InsertInline {
                node_id: line.to_storage(),
                expected: "See ".into(),
                at_utf8: 4,
                inline: InlineValue::Link {
                    url: "https://koru.do".into(),
                    label: Some("Koru".into()),
                },
            }],
            &context,
        )
        .unwrap();
        let node = doc.read(line).unwrap();
        let attrs = match &node.content {
            Content::Text { attrs, .. } => attrs.clone(),
            other => panic!("a text node: {other:?}"),
        };
        assert!(
            attrs.iter().any(|attr| matches!(
                &attr.value,
                AttrValue::Url(url) if url == "https://koru.do"
            ) && attr.label.as_deref() == Some("Koru")),
            "the link is an attribute of the line: {attrs:?}"
        );
        let runs = doc.runs(line).unwrap();
        assert!(
            runs.iter().any(|run| run.pill.is_some()),
            "and a pill in its runs"
        );

        // A bad address is refused before anything is written.
        let current = doc
            .read(line)
            .unwrap()
            .content
            .as_text()
            .unwrap()
            .to_owned();
        let refused = apply_ops(
            &mut doc,
            &[EditOperation::InsertInline {
                node_id: line.to_storage(),
                expected: current,
                at_utf8: 0,
                inline: InlineValue::Link {
                    url: "javascript:alert(1)".into(),
                    label: None,
                },
            }],
            &context,
        )
        .unwrap_err();
        assert_eq!(refused.code, "invalid_request");
    }

    #[test]
    fn set_language_refuses_anything_that_is_not_a_code_block() {
        let mut doc = WorkspaceDoc::create(CoreWorkspaceId::new(), "test").unwrap();
        let root = doc
            .insert(Parent::Root, Node::document("Prose").unwrap())
            .unwrap();
        let paragraph = doc
            .insert(Parent::Node(root), Node::paragraph("words").unwrap())
            .unwrap();
        let context = InlineContext {
            profile: CoreProfileId::new(),
            workspace: CoreWorkspaceId::new(),
            documents: HashMap::new(),
            files: HashMap::new(),
            attrs: AttrContext::default(),
        };

        let error = apply_ops(
            &mut doc,
            &[EditOperation::SetLanguage {
                node_id: paragraph.to_storage(),
                expected: "words".into(),
                language: Some("rust".into()),
            }],
            &context,
        )
        .expect_err("language on prose is a silent no-op waiting to happen");

        assert!(error.message.contains("code block"));
        assert_eq!(doc.read(paragraph).unwrap().meta.language, None);
    }

    #[test]
    fn a_seed_batch_can_name_its_code_blocks_language() {
        let mut doc = WorkspaceDoc::create(CoreWorkspaceId::new(), "test").unwrap();
        let root = doc
            .insert(Parent::Root, Node::document("Seeded").unwrap())
            .unwrap();
        let block = NodeId::new();
        let context = InlineContext {
            profile: CoreProfileId::new(),
            workspace: CoreWorkspaceId::new(),
            documents: HashMap::new(),
            files: HashMap::new(),
            attrs: AttrContext::default(),
        };

        apply_initial_ops(
            &mut doc,
            root,
            &[
                InitialOperation::Insert {
                    node_id: Some(block.to_storage()),
                    parent_id: root.to_storage(),
                    after_node_id: None,
                    kind: InsertKind::Code,
                    text: "print('hi')".into(),
                },
                InitialOperation::SetLanguage {
                    node_id: block.to_storage(),
                    expected: "print('hi')".into(),
                    language: Some("python".into()),
                },
            ],
            &context,
        )
        .unwrap();

        assert_eq!(
            doc.read(block).unwrap().meta.language.as_deref(),
            Some("python")
        );

        // The creation-time guard matches every other seeded op: the target
        // must be an earlier insert in this batch, never the root.
        let error = apply_initial_ops(
            &mut doc,
            root,
            &[InitialOperation::SetLanguage {
                node_id: root.to_storage(),
                expected: "Seeded".into(),
                language: Some("rust".into()),
            }],
            &context,
        )
        .expect_err("the title root is not an inserted code block");
        assert!(error.message.contains("earlier insert"));
    }

    // ------------------------------------------------------- callout looks

    /// A document holding one callout box with one line inside it, and an
    /// empty resolution context.
    fn a_callout_to_restyle() -> (WorkspaceDoc, NodeId, NodeId, NodeId, InlineContext) {
        let mut doc = WorkspaceDoc::create(CoreWorkspaceId::new(), "test").unwrap();
        let root = doc
            .insert(Parent::Root, Node::document("Looks").unwrap())
            .unwrap();
        let callout = doc
            .insert(Parent::Node(root), Node::callout(None, None).unwrap())
            .unwrap();
        let line = doc
            .insert(Parent::Node(callout), Node::paragraph("inside").unwrap())
            .unwrap();
        let context = InlineContext {
            profile: CoreProfileId::new(),
            workspace: CoreWorkspaceId::new(),
            documents: HashMap::new(),
            files: HashMap::new(),
            attrs: AttrContext::default(),
        };
        (doc, root, callout, line, context)
    }

    fn look(
        callout: NodeId,
        icon: Option<Option<&str>>,
        color: Option<Option<&str>>,
    ) -> EditOperation {
        EditOperation::SetCalloutLook {
            node_id: callout.to_storage(),
            expected: String::new(),
            icon: icon.map(|icon| icon.map(str::to_owned)),
            color: color.map(|color| color.map(str::to_owned)),
        }
    }

    #[test]
    fn set_callout_look_sets_each_field_alone_and_null_restores_the_default() {
        let (mut doc, root, callout, _, context) = a_callout_to_restyle();

        apply_ops(
            &mut doc,
            &[look(callout, Some(Some("⚠️")), Some(Some("red")))],
            &context,
        )
        .unwrap();
        let read = node_json(&doc.read(callout).unwrap(), Parent::Node(root), 0, 0, &[]);
        assert_eq!(read["kind"], "callout");
        assert_eq!(read["metadata"]["icon"], "⚠️");
        assert_eq!(read["metadata"]["colour"], "red");

        // Leaving a field out leaves it alone; `null` restores its default.
        apply_ops(&mut doc, &[look(callout, Some(None), None)], &context).unwrap();
        let node = doc.read(callout).unwrap();
        assert_eq!(node.meta.icon, None);
        assert_eq!(node.meta.colour.as_deref(), Some("red"));

        apply_ops(&mut doc, &[look(callout, None, Some(None))], &context).unwrap();
        assert_eq!(doc.read(callout).unwrap().meta.colour, None);
    }

    #[test]
    fn set_callout_look_stores_an_emoji_the_way_koru_spells_it() {
        let (mut doc, _, callout, _, context) = a_callout_to_restyle();

        // U+26A0 alone is the unqualified spelling; the box stores the
        // fully qualified one, which is what draws as a color emoji.
        apply_ops(
            &mut doc,
            &[look(callout, Some(Some("\u{26a0}")), None)],
            &context,
        )
        .unwrap();
        assert_eq!(
            doc.read(callout).unwrap().meta.icon.as_deref(),
            Some("\u{26a0}\u{fe0f}")
        );

        apply_ops(
            &mut doc,
            &[look(callout, Some(Some(" 🔥 ")), None)],
            &context,
        )
        .unwrap();
        assert_eq!(doc.read(callout).unwrap().meta.icon.as_deref(), Some("🔥"));
    }

    #[test]
    fn set_callout_look_refuses_what_it_cannot_draw_and_writes_nothing() {
        let (mut doc, _, callout, line, context) = a_callout_to_restyle();
        let before = doc.version().encode();

        let refused = |doc: &mut WorkspaceDoc, op: EditOperation| {
            apply_ops(doc, &[op], &context).expect_err("this look cannot be drawn")
        };

        let error = refused(&mut doc, look(callout, Some(Some("warning")), None));
        assert!(error.message.contains("one emoji"), "{}", error.message);
        let error = refused(&mut doc, look(callout, Some(Some("")), None));
        assert!(error.message.contains("one emoji"), "{}", error.message);
        let error = refused(&mut doc, look(callout, None, Some(Some("magenta"))));
        assert!(error.message.contains("red, orange"), "{}", error.message);

        // A good icon beside a bad color changes neither.
        refused(
            &mut doc,
            look(callout, Some(Some("🔥")), Some(Some("magenta"))),
        );
        let error = refused(&mut doc, look(callout, None, None));
        assert!(error.message.contains("icon, color or both"));

        // Only a callout has a look.
        let error = refused(&mut doc, look(line, Some(Some("🔥")), None));
        assert!(error.message.contains("callout"), "{}", error.message);

        let stale = EditOperation::SetCalloutLook {
            node_id: callout.to_storage(),
            expected: "not empty".into(),
            icon: Some(Some("🔥".into())),
            color: None,
        };
        assert_eq!(refused(&mut doc, stale).code, "precondition_failed");

        assert_eq!(doc.read(callout).unwrap().meta.icon, None);
        assert_eq!(
            doc.version().encode(),
            before,
            "a refused look writes no operation"
        );
    }

    #[test]
    fn set_callout_look_leaves_no_trace_when_nothing_changes() {
        let (mut doc, _, callout, _, context) = a_callout_to_restyle();
        apply_ops(
            &mut doc,
            &[look(callout, Some(Some("🔥")), Some(Some("blue")))],
            &context,
        )
        .unwrap();
        let before = doc.version().encode();

        // The same look again, and a `null` on a field that is already the
        // default: neither writes an operation, so neither is an undo step.
        apply_ops(
            &mut doc,
            &[look(callout, Some(Some("🔥")), Some(Some("blue")))],
            &context,
        )
        .unwrap();
        assert_eq!(doc.version().encode(), before);
        let (mut fresh, _, fresh_callout, _, context) = a_callout_to_restyle();
        let untouched = fresh.version().encode();
        apply_ops(
            &mut fresh,
            &[look(fresh_callout, Some(None), Some(None))],
            &context,
        )
        .unwrap();
        assert_eq!(fresh.version().encode(), untouched);
    }

    #[test]
    fn set_callout_look_tells_absent_from_null_and_accepts_the_stored_spelling() {
        let id = NodeId::new().to_storage();
        let parse = |fields: Value| -> EditOperation {
            let mut op = json!({"op": "set_callout_look", "node_id": id, "expected": ""});
            op.as_object_mut()
                .unwrap()
                .extend(fields.as_object().unwrap().clone());
            serde_json::from_value(op).expect("a well-formed look")
        };
        let fields = |op: EditOperation| match op {
            EditOperation::SetCalloutLook { icon, color, .. } => (icon, color),
            other => panic!("not a look: {other:?}"),
        };

        assert_eq!(
            fields(parse(json!({"color": "red"}))),
            (None, Some(Some("red".to_owned())))
        );
        assert_eq!(fields(parse(json!({"icon": null}))), (Some(None), None));
        // `colour` is what `read_document` reports; it names the same field.
        assert_eq!(
            fields(parse(json!({"colour": "blue"}))),
            (None, Some(Some("blue".to_owned())))
        );

        // What was sent is what is serialized: absent stays absent.
        let sent = serde_json::to_value(parse(json!({"icon": null}))).unwrap();
        assert!(sent["icon"].is_null() && sent.get("icon").is_some());
        assert!(sent.get("color").is_none());

        let misspelt =
            json!({"op": "set_callout_look", "node_id": id, "expected": "", "tint": "red"});
        assert!(serde_json::from_value::<EditOperation>(misspelt).is_err());
    }

    #[test]
    fn a_seed_batch_can_set_the_look_of_a_callout_it_inserted() {
        let mut doc = WorkspaceDoc::create(CoreWorkspaceId::new(), "test").unwrap();
        let root = doc
            .insert(Parent::Root, Node::document("Seeded").unwrap())
            .unwrap();
        let callout = NodeId::new();
        let context = InlineContext {
            profile: CoreProfileId::new(),
            workspace: CoreWorkspaceId::new(),
            documents: HashMap::new(),
            files: HashMap::new(),
            attrs: AttrContext::default(),
        };

        apply_initial_ops(
            &mut doc,
            root,
            &[
                InitialOperation::Insert {
                    node_id: Some(callout.to_storage()),
                    parent_id: root.to_storage(),
                    after_node_id: None,
                    kind: InsertKind::Callout,
                    text: "Mind the gap".into(),
                },
                InitialOperation::SetCalloutLook {
                    node_id: callout.to_storage(),
                    expected: String::new(),
                    icon: Some(Some("⚠️".into())),
                    color: Some(Some("orange".into())),
                },
            ],
            &context,
        )
        .unwrap();
        let node = doc.read(callout).unwrap();
        assert_eq!(node.meta.icon.as_deref(), Some("⚠️"));
        assert_eq!(node.meta.colour.as_deref(), Some("orange"));
        assert_eq!(doc.children(Parent::Node(callout)).unwrap().len(), 1);

        // The same guard as every seeded op: an earlier insert, never the root.
        let error = apply_initial_ops(
            &mut doc,
            root,
            &[InitialOperation::SetCalloutLook {
                node_id: root.to_storage(),
                expected: "Seeded".into(),
                icon: Some(Some("🔥".into())),
                color: None,
            }],
            &context,
        )
        .expect_err("the title root is not an inserted callout");
        assert!(error.message.contains("earlier insert"));
    }

    // -------------------------------------------------------------- diagrams
    //
    // A `mermaid` code block reads back with `diagram`: whether its text
    // draws, in the shape `koru_diagram::Status` serialises to and `MCP.md`
    // explains under Diagrams. The texts are koru-diagram's own fixtures,
    // included rather than copied, so the two crates cannot drift apart on
    // what a showcase contains. Nothing here touches a disk, a store or a
    // renderer: a document in memory, projected the way a tool projects it.

    const FLOWCHART_SHOWCASE: &str =
        include_str!("../../koru-diagram/tests/fixtures/flowchart-showcase.mmd");
    const SEQUENCE_SHOWCASE: &str =
        include_str!("../../koru-diagram/tests/fixtures/sequence-showcase.mmd");
    const BAD_ARROW_LINE7: &str =
        include_str!("../../koru-diagram/tests/fixtures/bad-arrow-line7.mmd");
    const PIE: &str = include_str!("../../koru-diagram/tests/fixtures/pie.mmd");
    const GANTT: &str = include_str!("../../koru-diagram/tests/fixtures/gantt.mmd");
    const EMPTY_DIAGRAM: &str = include_str!("../../koru-diagram/tests/fixtures/empty.mmd");

    /// One node **as `read_document` publishes it** — through `document_json`,
    /// so an assertion is about the projection a tool sees rather than a
    /// second reading of the model.
    fn published_node(doc: &WorkspaceDoc, node: NodeId) -> Value {
        let published = document_json(StoreDocumentId::new(), doc).unwrap();
        published["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|value| value["node_id"] == node.to_storage())
            .expect("the node is in the projection")
            .clone()
    }

    /// The `diagram` field of a code block holding `text` under `language`,
    /// or `None` when the projection carries no such field.
    fn published_diagram(language: Option<&str>, text: &str) -> Option<Value> {
        let mut doc = WorkspaceDoc::create(CoreWorkspaceId::new(), "test").unwrap();
        let root = doc
            .insert(Parent::Root, Node::document("Diagrams").unwrap())
            .unwrap();
        let block = doc
            .insert(Parent::Node(root), Node::code(text).unwrap())
            .unwrap();
        doc.set_language(block, language).unwrap();
        published_node(&doc, block).get("diagram").cloned()
    }

    /// `flowchart TD` with `n` boxes in one chain, one arrow per line.
    fn chain(n: usize) -> String {
        let mut text = String::from("flowchart TD\n");
        for i in 1..n {
            text.push_str(&format!("    N{} --> N{i}\n", i - 1));
        }
        text
    }

    #[test]
    fn a_flowchart_that_draws_reads_back_with_its_counts() {
        assert_eq!(
            published_diagram(Some("mermaid"), FLOWCHART_SHOWCASE),
            Some(json!({
                "status": "draws", "kind": "flowchart", "nodes": 10, "edges": 12, "groups": 2
            }))
        );
    }

    #[test]
    fn a_sequence_diagram_that_draws_reads_back_with_its_counts() {
        assert_eq!(
            published_diagram(Some("mermaid"), SEQUENCE_SHOWCASE),
            Some(json!({
                "status": "draws", "kind": "sequence",
                "participants": 4, "messages": 12, "notes": 2
            }))
        );
    }

    /// The line and the code are pinned. The message is the parser's own
    /// English, relayed and not owned here, so it is held to being present
    /// rather than to its wording.
    #[test]
    fn a_diagram_that_does_not_parse_names_its_line() {
        let diagram = published_diagram(Some("mermaid"), BAD_ARROW_LINE7).expect("a mermaid block");
        assert_eq!(diagram["status"], "not_parsed");
        assert_eq!(diagram["line"], 7);
        assert_eq!(diagram["code"], "merman.parse.diagram_parse");
        assert!(
            diagram["message"]
                .as_str()
                .is_some_and(|message| !message.is_empty()),
            "{diagram}"
        );
        assert_eq!(diagram.as_object().unwrap().len(), 4, "{diagram}");
    }

    #[test]
    fn a_pie_chart_reads_back_as_drawn_with_its_slices() {
        assert_eq!(
            published_diagram(Some("mermaid"), PIE),
            Some(json!({"status": "draws", "kind": "pie", "slices": 2}))
        );
    }

    #[test]
    fn a_kind_koru_does_not_draw_reads_back_as_such() {
        assert_eq!(
            published_diagram(Some("mermaid"), GANTT),
            Some(json!({"status": "kind_not_drawn", "kind": "gantt"}))
        );
        // Prose under the mermaid label: no diagram keyword at all.
        assert_eq!(
            published_diagram(Some("mermaid"), "hello world"),
            Some(json!({"status": "kind_not_drawn", "kind": null}))
        );
    }

    #[test]
    fn a_diagram_over_the_limit_reads_back_too_large() {
        assert_eq!(
            published_diagram(Some("mermaid"), &chain(1000)),
            Some(json!({"status": "too_large", "kind": "flowchart", "count": 1000}))
        );
    }

    #[test]
    fn an_empty_diagram_block_reads_back_empty() {
        assert_eq!(EMPTY_DIAGRAM, "");
        assert_eq!(
            published_diagram(Some("mermaid"), EMPTY_DIAGRAM),
            Some(json!({"status": "empty"}))
        );
    }

    /// Only a code block labelled exactly `mermaid` is inspected: not another
    /// grammar holding a flowchart, not an unlabelled block, not a differently
    /// cased label — `set_language` stores what it is given — and never a
    /// paragraph or the title, whatever their text says.
    #[test]
    fn only_a_mermaid_code_block_carries_a_diagram() {
        assert_eq!(published_diagram(Some("rust"), FLOWCHART_SHOWCASE), None);
        assert_eq!(published_diagram(None, FLOWCHART_SHOWCASE), None);
        assert_eq!(published_diagram(Some("Mermaid"), FLOWCHART_SHOWCASE), None);

        let mut doc = WorkspaceDoc::create(CoreWorkspaceId::new(), "test").unwrap();
        let root = doc
            .insert(Parent::Root, Node::document("flowchart LR").unwrap())
            .unwrap();
        let paragraph = doc
            .insert(Parent::Node(root), Node::paragraph("flowchart LR").unwrap())
            .unwrap();
        assert!(published_node(&doc, root).get("diagram").is_none());
        assert!(published_node(&doc, paragraph).get("diagram").is_none());
    }

    /// A seed batch is the other way a diagram is written, and
    /// `create_document` answers with the same projection a read does, so the
    /// status is in the creation result before any read.
    #[test]
    fn a_seeded_diagram_is_in_the_creation_projection() {
        let mut doc = WorkspaceDoc::create(CoreWorkspaceId::new(), "test").unwrap();
        let root = doc
            .insert(Parent::Root, Node::document("Seeded").unwrap())
            .unwrap();
        let block = NodeId::new();
        let context = InlineContext {
            profile: CoreProfileId::new(),
            workspace: CoreWorkspaceId::new(),
            documents: HashMap::new(),
            files: HashMap::new(),
            attrs: AttrContext::default(),
        };
        apply_initial_ops(
            &mut doc,
            root,
            &[
                InitialOperation::Insert {
                    node_id: Some(block.to_storage()),
                    parent_id: root.to_storage(),
                    after_node_id: None,
                    kind: InsertKind::Code,
                    text: GANTT.into(),
                },
                InitialOperation::SetLanguage {
                    node_id: block.to_storage(),
                    expected: GANTT.into(),
                    language: Some("mermaid".into()),
                },
            ],
            &context,
        )
        .unwrap();
        assert_eq!(
            published_node(&doc, block)["diagram"],
            json!({"status": "kind_not_drawn", "kind": "gantt"})
        );
    }

    /// **A host with no disk has no folders on it**: the hosted, embedded
    /// Store answers the folder tools plainly rather than dialling a gateway
    /// it does not have.
    #[test]
    fn an_embedded_host_has_no_folders_on_disk() {
        let store = MemoryStore::new();
        let backend = store.backend();
        let error = backend
            .invoke(
                &RequestContext::local(),
                external_folders::LIST_FOLDERS,
                json!({"workspace_id": store.workspace.to_storage()}),
            )
            .unwrap_err();
        assert_eq!(error.code, "external_folders_unavailable");
    }

    /// The whole path an agent takes, through the embedded store: `insert` a
    /// code block and `set_language` it `mermaid` in one `edit_document`
    /// batch, then read. The status rides on the read; nothing is written
    /// back, and the nodes beside the block stay as they were.
    #[test]
    fn repeated_edits_add_one_peer_to_the_document_not_one_per_call() {
        let store = MemoryStore::new();
        let page = store.add_page("Peers");
        let pool = std::env::temp_dir().join(format!("koru-mcp-peers-{}", NodeId::new()));
        let backend = store.backend().with_peer_pool(pool.clone());
        let workspace_id = store.workspace.to_storage();
        let document_id = page.to_storage();
        let peers = || {
            WorkspaceDoc::from_snapshot(&store.snapshots.lock().unwrap()[&page])
                .unwrap()
                .version()
                .len()
        };
        let before = peers();
        for i in 0..10 {
            let read = call(
                &backend,
                "read_document",
                json!({"workspace_id": workspace_id, "document_id": document_id}),
            )
            .unwrap();
            call(
                &backend,
                "edit_document",
                json!({
                    "workspace_id": workspace_id,
                    "document_id": document_id,
                    "base_revision": read["revision"],
                    "operations": [{
                        "op": "insert",
                        "node_id": NodeId::new().to_storage(),
                        "parent_id": read["root_node_id"],
                        "after_node_id": null,
                        "kind": "paragraph",
                        "text": format!("edit {i}"),
                    }]
                }),
            )
            .unwrap();
        }
        assert_eq!(
            peers(),
            before + 1,
            "ten edits from one bridge are one version-vector entry"
        );
        // A second bridge on the same install finds the slot clean and reuses it.
        let again = store.backend().with_peer_pool(pool.clone());
        drop(backend);
        let read = call(
            &again,
            "read_document",
            json!({"workspace_id": workspace_id, "document_id": document_id}),
        )
        .unwrap();
        call(
            &again,
            "edit_document",
            json!({
                "workspace_id": workspace_id,
                "document_id": document_id,
                "base_revision": read["revision"],
                "operations": [{
                    "op": "insert",
                    "node_id": NodeId::new().to_storage(),
                    "parent_id": read["root_node_id"],
                    "after_node_id": null,
                    "kind": "paragraph",
                    "text": "after a restart",
                }]
            }),
        )
        .unwrap();
        assert_eq!(
            peers(),
            before + 1,
            "a restarted bridge reuses the clean peer"
        );
        let _ = std::fs::remove_dir_all(&pool);
    }

    #[test]
    fn a_diagram_written_through_edit_document_reads_back_drawing() {
        let store = MemoryStore::new();
        let page = store.add_page("Diagrams");
        let backend = store.backend();
        let workspace_id = store.workspace.to_storage();
        let document_id = page.to_storage();

        let read = call(
            &backend,
            "read_document",
            json!({"workspace_id": workspace_id, "document_id": document_id}),
        )
        .unwrap();
        let block = NodeId::new().to_storage();
        call(
            &backend,
            "edit_document",
            json!({
                "workspace_id": workspace_id,
                "document_id": document_id,
                "base_revision": read["revision"],
                "operations": [
                    {
                        "op": "insert",
                        "node_id": block,
                        "parent_id": read["root_node_id"],
                        "after_node_id": null,
                        "kind": "code",
                        "text": SEQUENCE_SHOWCASE,
                    },
                    {
                        "op": "set_language",
                        "node_id": block,
                        "expected": SEQUENCE_SHOWCASE,
                        "language": "mermaid",
                    },
                ]
            }),
        )
        .unwrap();

        let reread = call(
            &backend,
            "read_document",
            json!({"workspace_id": workspace_id, "document_id": document_id}),
        )
        .unwrap();
        let nodes = reread["nodes"].as_array().unwrap();
        let node = nodes
            .iter()
            .find(|node| node["node_id"] == block)
            .expect("the block is in the read");
        assert_eq!(node["kind"], "code");
        assert_eq!(node["metadata"]["language"], "mermaid");
        assert_eq!(node["content"]["text"], SEQUENCE_SHOWCASE);
        assert_eq!(
            node["diagram"],
            json!({
                "status": "draws", "kind": "sequence",
                "participants": 4, "messages": 12, "notes": 2
            })
        );
        for other in nodes.iter().filter(|node| node["node_id"] != block) {
            assert!(other.get("diagram").is_none(), "{other}");
        }
        // The store holds exactly what was written: the block and its
        // language, and no status.
        let stored = WorkspaceDoc::from_snapshot(&store.snapshots.lock().unwrap()[&page]).unwrap();
        let stored_block = stored.read(NodeId::parse(&block).unwrap()).unwrap();
        assert_eq!(stored_block.meta.language.as_deref(), Some("mermaid"));
    }

    // ------------------------------------------------------------ attributes

    /// A document holding one task, and an empty resolution context. Every
    /// attribute test starts here so the assertions are about the operation
    /// rather than about the fixture.
    fn a_task_to_annotate() -> (WorkspaceDoc, NodeId, InlineContext) {
        let (doc, task, _, context) = two_tasks_to_annotate();
        (doc, task, context)
    }

    /// The same fixture with a second row, for the tests that copy a value
    /// from one node to another.
    fn two_tasks_to_annotate() -> (WorkspaceDoc, NodeId, NodeId, InlineContext) {
        let mut doc = WorkspaceDoc::create(CoreWorkspaceId::new(), "test").unwrap();
        let root = doc
            .insert(Parent::Root, Node::document("Plan").unwrap())
            .unwrap();
        let task = doc
            .insert(Parent::Node(root), Node::task("Ship it").unwrap())
            .unwrap();
        let second = doc
            .insert(Parent::Node(root), Node::task("Also").unwrap())
            .unwrap();
        let context = InlineContext {
            profile: CoreProfileId::new(),
            workspace: CoreWorkspaceId::new(),
            documents: HashMap::new(),
            files: HashMap::new(),
            attrs: AttrContext::default(),
        };
        (doc, task, second, context)
    }

    /// One node's attributes **as `read_document` publishes them** — through
    /// `document_json`, not through a second reading of the model. That is the
    /// whole point of the round trip: the two functions have to agree, so the
    /// assertion must go through the projection a tool actually sees.
    fn published_attributes(doc: &WorkspaceDoc, node: NodeId) -> Vec<Value> {
        published_node(doc, node)["content"]["attributes"]
            .as_array()
            .cloned()
            .unwrap_or_default()
    }

    fn published_value(doc: &WorkspaceDoc, node: NodeId, key: &str) -> Option<Value> {
        published_attributes(doc, node)
            .into_iter()
            .find(|attr| attr["role"] == key)
            .map(|attr| attr["value"].clone())
    }

    #[test]
    fn set_attribute_writes_the_three_system_keys_and_they_read_back() {
        let (mut doc, task, context) = a_task_to_annotate();

        apply_ops(
            &mut doc,
            &[
                EditOperation::SetAttribute {
                    node_id: task.to_storage(),
                    expected: "Ship it".into(),
                    key: "koru.due".into(),
                    value: AttributeValue::Date {
                        value: "2026-08-30".into(),
                    },
                },
                EditOperation::SetAttribute {
                    node_id: task.to_storage(),
                    expected: "Ship it".into(),
                    key: "koru.priority".into(),
                    value: AttributeValue::Text {
                        value: "high".into(),
                    },
                },
                EditOperation::SetAttribute {
                    node_id: task.to_storage(),
                    expected: "Ship it".into(),
                    key: "koru.color".into(),
                    value: AttributeValue::Text {
                        value: "teal".into(),
                    },
                },
            ],
            &context,
        )
        .unwrap();

        assert_eq!(
            published_value(&doc, task, "koru.due"),
            Some(json!({"type":"date", "value":"2026-08-30"}))
        );
        assert_eq!(
            published_value(&doc, task, "koru.priority"),
            Some(json!({"type":"text", "value":"high"}))
        );
        assert_eq!(
            published_value(&doc, task, "koru.color"),
            Some(json!({"type":"text", "value":"teal"}))
        );
    }

    /// **The symmetry that makes the vocabulary usable.** A tool that reads a
    /// value off one node must be able to write the identical JSON onto
    /// another without understanding it. Every shape `attr_json` emits for a
    /// settable value is fed straight back through `set_attribute`, and what
    /// comes out of the projection the second time has to be the same object.
    ///
    /// It runs through the projection at both ends deliberately: comparing an
    /// `AttrValue` to itself would pass while `attr_json` and `AttributeValue`
    /// disagreed about a field name, which is the drift this pins.
    #[test]
    fn a_published_attribute_value_writes_back_unchanged() {
        let zone = TimeZoneName::parse("Europe/Zurich").unwrap();
        let written = [
            (
                "koru.due",
                AttrValue::Date(DateOnly::parse("2026-08-30").unwrap()),
            ),
            (
                "koru.due",
                AttrValue::ZonedDateTime(ZonedDateTime::new(1_787_000_000_000, zone)),
            ),
            ("koru.priority", AttrValue::Text("urgent".into())),
            ("koru.color", AttrValue::Text("purple".into())),
            ("koru.tag", AttrValue::Text(TagId::new().to_storage())),
            ("custom.count", AttrValue::Number(3.0)),
            ("custom.flag", AttrValue::Bool(true)),
            ("custom.note", AttrValue::Text("a note".into())),
            (
                "custom.when",
                AttrValue::FloatingDateTime(
                    FloatingDateTime::parse("2026-08-30T09:00:00").unwrap(),
                ),
            ),
        ];
        // The three custom definitions the workspace would hold; the system
        // keys answer for themselves.
        let mut context = AttrContext::default();
        for (key, value_type) in [
            ("custom.count", koru_core::ValueType::Number),
            ("custom.flag", koru_core::ValueType::Boolean),
            ("custom.note", koru_core::ValueType::Text),
            ("custom.when", koru_core::ValueType::FloatingDateTime),
        ] {
            context.definitions.insert(
                key.into(),
                AttributeDefinition::custom(key, key, value_type),
            );
        }

        for (key, value) in written {
            let (mut doc, task, second, mut inline) = two_tasks_to_annotate();
            inline.attrs = AttrContext {
                tags: HashMap::new(),
                definitions: context.definitions.clone(),
            };

            // Put the value there the way the model does, then read it the way
            // a tool does.
            match koru_core::attributes::system_definition(key) {
                Some(_) => doc.set_attribute(task, key, value.clone()).map(|_| ()),
                None => doc
                    .set_attribute_defined(task, &inline.attrs.definitions[key], value.clone())
                    .map(|_| ()),
            }
            .unwrap();
            let published = published_value(&doc, task, key).expect("the value is published");

            // Write that exact JSON back onto another node.
            let parsed: AttributeValue = serde_json::from_value(published.clone())
                .unwrap_or_else(|e| panic!("{key} does not parse back: {e} ({published})"));
            apply_ops(
                &mut doc,
                &[EditOperation::SetAttribute {
                    node_id: second.to_storage(),
                    expected: "Also".into(),
                    key: key.into(),
                    value: parsed,
                }],
                &inline,
            )
            .unwrap_or_else(|e| panic!("{key} does not write back: {e}"));

            assert_eq!(
                published_value(&doc, second, key),
                Some(published),
                "{key} did not survive the round trip"
            );
        }
    }

    /// Clearing a key that is not there is a **guarded no-op**, and the guard
    /// is the model's. Asserting on the document version rather than on the
    /// absence of the attribute is what catches the phantom: a delete of an
    /// absent key still writes an op, and that op is an undo step the person
    /// at the keyboard has to press through.
    #[test]
    fn clearing_an_absent_key_writes_nothing() {
        let (mut doc, task, context) = a_task_to_annotate();
        let before = doc.version();

        apply_ops(
            &mut doc,
            &[EditOperation::ClearAttribute {
                node_id: task.to_storage(),
                expected: "Ship it".into(),
                key: "koru.priority".into(),
            }],
            &context,
        )
        .unwrap();

        assert_eq!(doc.version(), before, "an absent key left an operation");
        assert!(published_attributes(&doc, task).is_empty());
    }

    #[test]
    fn clear_attribute_removes_the_value_that_is_there() {
        let (mut doc, task, context) = a_task_to_annotate();
        doc.set_attribute(task, "koru.priority", AttrValue::Text("low".into()))
            .unwrap();
        assert!(published_value(&doc, task, "koru.priority").is_some());

        apply_ops(
            &mut doc,
            &[EditOperation::ClearAttribute {
                node_id: task.to_storage(),
                expected: "Ship it".into(),
                key: "koru.priority".into(),
            }],
            &context,
        )
        .unwrap();

        assert_eq!(published_value(&doc, task, "koru.priority"), None);
    }

    // ------------------------------- content- and priority-changed activity (T-0)
    //
    // Two events this host owes that no command produces:
    // `task.content.changed`, whose burst is **the call**, and
    // `task.priority.changed`, which the priority door owes when — and only
    // when — the target is already a task ([ADR-286]).

    /// The events one batch would append, in delivery order.
    fn appended(wrapper: &tasks::Wrapper) -> Vec<&'static str> {
        wrapper
            .attempts()
            .into_iter()
            .map(|attempt| attempt.event)
            .collect()
    }

    /// Make the fixture's row an actual task. `Node::task` is a *kind*; a task
    /// is a marker or a due, and nothing else (ADR-272).
    fn make_it_a_task(doc: &mut WorkspaceDoc, node: NodeId) {
        koru_core::tasks::ensure_task(doc, node, koru_core::attributes::TaskReason::Explicit)
            .unwrap();
    }

    /// **MCP's burst is the call**, and the wrapper dedupes by task: forty
    /// rewrites of one task's text are one `task.content.changed`, never forty.
    #[test]
    fn a_batch_of_text_edits_on_one_task_is_one_content_event() {
        let (mut doc, task, context) = a_task_to_annotate();
        make_it_a_task(&mut doc, task);

        let mut operations = Vec::new();
        let mut expected = "Ship it".to_string();
        for step in 0..40 {
            let next = format!("Ship it {step}");
            operations.push(EditOperation::ReplaceText {
                node_id: task.to_storage(),
                expected: std::mem::replace(&mut expected, next.clone()),
                text: next,
            });
        }

        let wrapper = apply_ops(&mut doc, &operations, &context).unwrap();
        assert_eq!(appended(&wrapper), vec!["task.content.changed"]);
    }

    /// Two tasks in one call are one event each: the rule is *one per task per
    /// burst*, with the call standing in for the burst.
    #[test]
    fn two_tasks_edited_in_one_call_are_one_content_event_each() {
        let (mut doc, first, second, context) = two_tasks_to_annotate();
        make_it_a_task(&mut doc, first);
        make_it_a_task(&mut doc, second);

        let wrapper = apply_ops(
            &mut doc,
            &[
                EditOperation::ReplaceText {
                    node_id: first.to_storage(),
                    expected: "Ship it".into(),
                    text: "Ship it today".into(),
                },
                EditOperation::ReplaceText {
                    node_id: second.to_storage(),
                    expected: "Also".into(),
                    text: "Also this".into(),
                },
            ],
            &context,
        )
        .unwrap();
        assert_eq!(
            appended(&wrapper),
            vec!["task.content.changed", "task.content.changed"]
        );
    }

    /// **Never the text**, and never a plain row. The event has no attrs at all
    /// and no correlation — it belongs to no command, so it is its own chain
    /// root — and a paragraph that is not a task owes nothing.
    #[test]
    fn a_content_event_carries_nothing_and_a_plain_row_owes_none() {
        let (mut doc, task, plain, context) = two_tasks_to_annotate();
        make_it_a_task(&mut doc, task);

        let wrapper = apply_ops(
            &mut doc,
            &[
                EditOperation::ReplaceText {
                    node_id: plain.to_storage(),
                    expected: "Also".into(),
                    text: "Also this".into(),
                },
                EditOperation::ReplaceText {
                    node_id: task.to_storage(),
                    expected: "Ship it".into(),
                    text: "Ship it today".into(),
                },
            ],
            &context,
        )
        .unwrap();

        let attempts = wrapper.attempts();
        assert_eq!(attempts.len(), 1, "only the task's own text counts");
        assert_eq!(attempts[0].event, "task.content.changed");
        assert!(
            attempts[0].attrs.is_empty(),
            "no attrs at all — the text is what it must never carry"
        );
        assert_eq!(attempts[0].correlation, None, "its own chain root");
        assert_eq!(attempts[0].subject.node, task.as_uuid());
    }

    /// Re-asserting the text a task already has writes no op, and an event
    /// saying somebody was editing when nobody was is worse than none.
    #[test]
    fn rewriting_a_task_with_its_own_text_owes_no_content_event() {
        let (mut doc, task, context) = a_task_to_annotate();
        make_it_a_task(&mut doc, task);

        let wrapper = apply_ops(
            &mut doc,
            &[EditOperation::ReplaceText {
                node_id: task.to_storage(),
                expected: "Ship it".into(),
                text: "Ship it".into(),
            }],
            &context,
        )
        .unwrap();
        assert!(wrapper.is_empty());
    }

    /// A pill is an anchor character in the row's own text, so inserting one
    /// into a task is that task's content changing.
    #[test]
    fn inserting_a_pill_into_a_task_is_a_content_change() {
        let (mut doc, task, second, mut context) = two_tasks_to_annotate();
        make_it_a_task(&mut doc, task);
        let document = StoreDocumentId::new();
        context.documents.insert(document, "Plan".into());

        let wrapper = apply_ops(
            &mut doc,
            &[EditOperation::InsertInline {
                node_id: task.to_storage(),
                expected: "Ship it".into(),
                at_utf8: 4,
                inline: InlineValue::Document {
                    document_id: document.to_storage(),
                    node_id: None,
                    label: None,
                },
            }],
            &context,
        )
        .unwrap();
        assert_eq!(appended(&wrapper), vec!["task.content.changed"]);
        let _ = second;
    }

    /// **The priority door**: `koru.priority` on a node that is already a task
    /// takes the ordinary attribute door — no command, no marker, no lifecycle —
    /// and then owes one `task.priority.changed`, `set` the first time.
    #[test]
    fn priority_on_a_task_owes_one_event() {
        let (mut doc, task, context) = a_task_to_annotate();
        make_it_a_task(&mut doc, task);

        let wrapper = apply_ops(
            &mut doc,
            &[EditOperation::SetAttribute {
                node_id: task.to_storage(),
                expected: "Ship it".into(),
                key: "koru.priority".into(),
                value: AttributeValue::Text {
                    value: "high".into(),
                },
            }],
            &context,
        )
        .unwrap();

        let attempts = wrapper.attempts();
        assert_eq!(attempts.len(), 1);
        assert_eq!(attempts[0].event, "task.priority.changed");
        assert_eq!(
            attempts[0].attrs,
            vec![
                ("change", tasks::AttrToken::Token("set")),
                ("priority", tasks::AttrToken::Token("high")),
            ]
        );
        assert_eq!(
            published_value(&doc, task, "koru.priority"),
            Some(json!({"type":"text", "value":"high"})),
            "and the ordinary door still did the write"
        );
    }

    /// **Priority on a plain node emits nothing** — ADR-273's table says *only
    /// when the target already `is_task`*, and a priority is not a thing that
    /// makes one.
    #[test]
    fn priority_on_a_plain_node_owes_nothing() {
        let (mut doc, task, context) = a_task_to_annotate();

        let wrapper = apply_ops(
            &mut doc,
            &[EditOperation::SetAttribute {
                node_id: task.to_storage(),
                expected: "Ship it".into(),
                key: "koru.priority".into(),
                value: AttributeValue::Text {
                    value: "high".into(),
                },
            }],
            &context,
        )
        .unwrap();

        assert!(wrapper.is_empty(), "a plain row owes no task activity");
        assert!(
            !koru_core::tasks::is_task_node(&doc, task).unwrap(),
            "and writing a priority did not make it a task"
        );
    }

    /// The three tokens the row declares, over the door's two halves: `set`,
    /// then `changed`, then `cleared` — and `priority` absent once it is gone,
    /// because absence means removed and never `low`.
    #[test]
    fn the_priority_door_names_set_changed_and_cleared() {
        let (mut doc, task, context) = a_task_to_annotate();
        make_it_a_task(&mut doc, task);
        let set = |value: &str| EditOperation::SetAttribute {
            node_id: task.to_storage(),
            expected: "Ship it".into(),
            key: "koru.priority".into(),
            value: AttributeValue::Text {
                value: value.into(),
            },
        };

        for (operation, change, priority) in [
            (set("low"), "set", Some("low")),
            (set("urgent"), "changed", Some("urgent")),
            (
                EditOperation::ClearAttribute {
                    node_id: task.to_storage(),
                    expected: "Ship it".into(),
                    key: "koru.priority".into(),
                },
                "cleared",
                None,
            ),
        ] {
            let wrapper = apply_ops(&mut doc, &[operation], &context).unwrap();
            let attempts = wrapper.attempts();
            assert_eq!(attempts.len(), 1, "{change}");
            assert_eq!(attempts[0].event, "task.priority.changed");
            let mut expected = vec![("change", tasks::AttrToken::Token(change))];
            if let Some(priority) = priority {
                expected.push(("priority", tasks::AttrToken::Token(priority)));
            }
            assert_eq!(attempts[0].attrs, expected, "{change}");
        }
    }

    /// A value the task already had writes no op, so it owes no event either.
    /// The guard is the comparison, not the key.
    #[test]
    fn re_asserting_a_priority_owes_nothing() {
        let (mut doc, task, context) = a_task_to_annotate();
        make_it_a_task(&mut doc, task);
        doc.set_attribute(task, "koru.priority", AttrValue::Text("high".into()))
            .unwrap();

        let wrapper = apply_ops(
            &mut doc,
            &[EditOperation::SetAttribute {
                node_id: task.to_storage(),
                expected: "Ship it".into(),
                key: "koru.priority".into(),
                value: AttributeValue::Text {
                    value: "high".into(),
                },
            }],
            &context,
        )
        .unwrap();
        assert!(wrapper.is_empty());
    }

    /// Clearing a priority a task never had is already a guarded no-op at the
    /// attribute door; it owes no event for the same reason.
    #[test]
    fn clearing_a_priority_a_task_never_had_owes_nothing() {
        let (mut doc, task, context) = a_task_to_annotate();
        make_it_a_task(&mut doc, task);

        let wrapper = apply_ops(
            &mut doc,
            &[EditOperation::ClearAttribute {
                node_id: task.to_storage(),
                expected: "Ship it".into(),
                key: "koru.priority".into(),
            }],
            &context,
        )
        .unwrap();
        assert!(wrapper.is_empty());
    }

    /// A key nothing defines is refused on both doors. A `clear` that shrugged
    /// would be indistinguishable from a successful one, which is exactly the
    /// "never turn a bad field into a successful no-op" rule.
    #[test]
    fn an_undefined_key_is_refused_by_both_set_and_clear() {
        for operation in [
            EditOperation::SetAttribute {
                node_id: String::new(),
                expected: "Ship it".into(),
                key: "koru.invented".into(),
                value: AttributeValue::Text { value: "x".into() },
            },
            EditOperation::ClearAttribute {
                node_id: String::new(),
                expected: "Ship it".into(),
                key: "koru.invented".into(),
            },
        ] {
            let (mut doc, task, context) = a_task_to_annotate();
            let operation = match operation {
                EditOperation::SetAttribute {
                    expected,
                    key,
                    value,
                    ..
                } => EditOperation::SetAttribute {
                    node_id: task.to_storage(),
                    expected,
                    key,
                    value,
                },
                EditOperation::ClearAttribute { expected, key, .. } => {
                    EditOperation::ClearAttribute {
                        node_id: task.to_storage(),
                        expected,
                        key,
                    }
                }
                other => other,
            };
            let error = apply_ops(&mut doc, &[operation], &context)
                .expect_err("an invented key names nothing");
            assert_eq!(error.code, "unknown_attribute");
            assert!(error.message.contains("koru.invented"));
        }
    }

    /// The model owns validation and its refusal reaches the wire intact — a
    /// structured code and the key, never a panic and never a silent write.
    #[test]
    fn a_value_that_does_not_fit_its_key_is_a_structured_error() {
        for (key, value, expected) in [
            // A floating wall clock offered to a *shared* deadline (ADR-183).
            (
                "koru.due",
                AttributeValue::DatetimeFloating {
                    wall: "2026-08-30T09:00:00".into(),
                },
                "floating wall clock",
            ),
            // A token outside the select's options.
            (
                "koru.priority",
                AttributeValue::Text {
                    value: "screaming".into(),
                },
                "options",
            ),
            // The wrong type entirely.
            (
                "koru.color",
                AttributeValue::Number { value: 4.0 },
                "expects a select value",
            ),
            // A personal key never lands on a shared node.
            (
                "koru.plan",
                AttributeValue::DatetimeFloating {
                    wall: "2026-08-30T09:00:00".into(),
                },
                "personal",
            ),
            // A tag attribute takes an id, not a name.
            (
                "koru.tag",
                AttributeValue::Text {
                    value: "home".into(),
                },
                "tag id",
            ),
        ] {
            let (mut doc, task, context) = a_task_to_annotate();
            let error = apply_ops(
                &mut doc,
                &[EditOperation::SetAttribute {
                    node_id: task.to_storage(),
                    expected: "Ship it".into(),
                    key: key.into(),
                    value,
                }],
                &context,
            )
            .unwrap_err();

            assert_eq!(error.code, "attribute_rejected", "{key}");
            assert!(
                error.message.contains(expected),
                "{key}: {:?} does not say {expected}",
                error.message
            );
            assert_eq!(error.details.as_ref().unwrap()["key"], key);
            assert!(
                published_value(&doc, task, key).is_none(),
                "{key} was written anyway"
            );
        }
    }

    #[test]
    fn a_malformed_temporal_value_is_refused_before_the_model_sees_it() {
        for value in [
            AttributeValue::Date {
                value: "2026-9-1".into(),
            },
            AttributeValue::DatetimeFloating {
                wall: "2026-08-30 09:00".into(),
            },
            AttributeValue::DatetimeZoned {
                instant_ms: 0,
                timezone: "+02:00".into(),
            },
        ] {
            let error = value
                .to_core()
                .expect_err("a malformed value must not parse");
            assert_eq!(error.code, "invalid_request");
        }
    }

    // ------------------------------------------------------------------ tags

    #[test]
    fn add_tag_by_a_name_that_exists_reuses_that_record() {
        let mut system = SystemDoc::create().unwrap();
        let existing = system.create_tag("home", None, 1).unwrap();

        let operations = [EditOperation::AddTag {
            node_id: NodeId::new().to_storage(),
            expected: String::new(),
            // Folded for identity, preserved for display: `#HOME` is `#home`.
            tag: Some("HOME".into()),
            tag_id: None,
        }];
        let (context, created) = AttrRequests::read(&operations)
            .unwrap()
            .resolve(&mut system, 2)
            .unwrap();

        assert_eq!(context.tags.get("home"), Some(&existing));
        assert!(!created, "reuse must not write to the tag table");
        assert_eq!(system.tags().len(), 1);
        assert_eq!(
            system.tags()[0].name,
            "home",
            "display stays as first typed"
        );
    }

    #[test]
    fn add_tag_by_a_new_name_creates_it() {
        let mut system = SystemDoc::create().unwrap();
        let operations = [EditOperation::AddTag {
            node_id: NodeId::new().to_storage(),
            expected: String::new(),
            tag: Some("mvp".into()),
            tag_id: None,
        }];

        let (context, created) = AttrRequests::read(&operations)
            .unwrap()
            .resolve(&mut system, 1)
            .unwrap();

        assert!(created);
        let id = *context.tags.get("mvp").expect("the tag was resolved");
        assert_eq!(
            system.tag_entry(id).map(|entry| entry.name),
            Some("mvp".into())
        );
    }

    /// A `/`-path creates its parents, so `fun` is a real tag in its own right
    /// rather than a prefix of somebody else's name (ADR-185). That belongs to
    /// `create_tag`; this pins that the MCP route goes through it.
    #[test]
    fn add_tag_by_a_path_creates_its_parents() {
        let mut system = SystemDoc::create().unwrap();
        let operations = [EditOperation::AddTag {
            node_id: NodeId::new().to_storage(),
            expected: String::new(),
            tag: Some("fun/home".into()),
            tag_id: None,
        }];

        AttrRequests::read(&operations)
            .unwrap()
            .resolve(&mut system, 1)
            .unwrap();

        let names: Vec<String> = system.tags().into_iter().map(|entry| entry.name).collect();
        assert_eq!(names, vec!["fun".to_string(), "fun/home".into()]);
    }

    /// **A removal never writes to the tag table on its way past.** Naming a
    /// tag nobody has ever created removes nothing and creates nothing; the
    /// alternative — create-then-remove — would leave a workspace collecting
    /// tags from an agent's typos.
    #[test]
    fn remove_tag_by_an_unknown_name_creates_nothing() {
        let mut system = SystemDoc::create().unwrap();
        let operations = [EditOperation::RemoveTag {
            node_id: NodeId::new().to_storage(),
            expected: String::new(),
            tag: Some("never-existed".into()),
            tag_id: None,
        }];

        let asked = AttrRequests::read(&operations).unwrap();
        assert!(!asked.creates(), "a removal must not ask for creation");
        let (context, created) = asked.resolve(&mut system, 1).unwrap();

        assert!(context.tags.is_empty());
        assert!(!created);
        assert!(system.tags().is_empty());
    }

    #[test]
    fn remove_tag_removes_only_the_named_one() {
        let (mut doc, task, mut context) = a_task_to_annotate();
        let keep = TagId::new();
        let go = TagId::new();
        doc.add_tag(task, keep).unwrap();
        doc.add_tag(task, go).unwrap();
        context.attrs.tags.insert("go".into(), go);

        apply_ops(
            &mut doc,
            &[EditOperation::RemoveTag {
                node_id: task.to_storage(),
                expected: "Ship it".into(),
                tag: Some("go".into()),
                tag_id: None,
            }],
            &context,
        )
        .unwrap();

        let left: Vec<TagId> = doc.read(task).unwrap().tag_ids().collect();
        assert_eq!(left, vec![keep]);
    }

    /// The id form is accepted because a `koru.tag` value read off one node is
    /// already an id, and refusing it would make an agent invent a name for a
    /// tag it can see.
    #[test]
    fn a_tag_can_also_be_named_by_its_id() {
        let (mut doc, task, context) = a_task_to_annotate();
        let id = TagId::new();

        apply_ops(
            &mut doc,
            &[EditOperation::AddTag {
                node_id: task.to_storage(),
                expected: "Ship it".into(),
                tag: None,
                tag_id: Some(id.to_storage()),
            }],
            &context,
        )
        .unwrap();

        assert_eq!(
            doc.read(task).unwrap().tag_ids().collect::<Vec<_>>(),
            vec![id]
        );
    }

    #[test]
    fn a_tag_operation_takes_exactly_one_of_tag_and_tag_id() {
        let id = TagId::new().to_storage();
        for (tag, tag_id, expected) in [
            (Some("home".to_string()), Some(id.clone()), "never both"),
            (None, None, "needs a tag name"),
            (Some("///".to_string()), None, "empty once separators"),
            (None, Some("not-a-uuid".to_string()), "not a UUID"),
        ] {
            let (mut doc, task, context) = a_task_to_annotate();
            let error = apply_ops(
                &mut doc,
                &[EditOperation::AddTag {
                    node_id: task.to_storage(),
                    expected: "Ship it".into(),
                    tag,
                    tag_id,
                }],
                &context,
            )
            .expect_err("an ambiguous tag reference must be refused");
            assert!(
                error.message.contains(expected),
                "{:?} does not say {expected}",
                error.message
            );
        }
    }

    /// A batch that names no tag and no custom key never opens the system
    /// document. That is the cost control: an ordinary text edit stays one
    /// store round trip.
    #[test]
    fn an_ordinary_batch_asks_the_system_document_nothing() {
        let operations = [
            EditOperation::ReplaceText {
                node_id: NodeId::new().to_storage(),
                expected: String::new(),
                text: "hello".into(),
            },
            // A *system* key answers from the registry in code, so it is not a
            // question for the workspace either.
            EditOperation::SetAttribute {
                node_id: NodeId::new().to_storage(),
                expected: String::new(),
                key: "koru.due".into(),
                value: AttributeValue::Date {
                    value: "2026-08-30".into(),
                },
            },
            EditOperation::AddTag {
                node_id: NodeId::new().to_storage(),
                expected: String::new(),
                tag: None,
                tag_id: Some(TagId::new().to_storage()),
            },
        ];

        assert!(AttrRequests::read(&operations).unwrap().is_empty());
    }

    /// A custom key resolves through the *workspace's* definition, which lives
    /// in the system document — the seam that keeps a workspace's own
    /// vocabulary out of this build's registry.
    #[test]
    fn a_custom_key_resolves_through_the_workspace_definition() {
        let mut system = SystemDoc::create().unwrap();
        system
            .define(&AttributeDefinition::custom(
                "team.effort",
                "Effort",
                koru_core::ValueType::Number,
            ))
            .unwrap();

        let (mut doc, task, mut inline) = a_task_to_annotate();
        let operations = [EditOperation::SetAttribute {
            node_id: task.to_storage(),
            expected: "Ship it".into(),
            key: "team.effort".into(),
            value: AttributeValue::Number { value: 5.0 },
        }];
        let asked = AttrRequests::read(&operations).unwrap();
        assert_eq!(asked.keys, vec!["team.effort"]);
        inline.attrs = asked.resolve(&mut system, 1).unwrap().0;

        apply_ops(&mut doc, &operations, &inline).unwrap();

        assert_eq!(
            published_value(&doc, task, "team.effort"),
            Some(json!({"type":"number", "value":5.0}))
        );
    }

    /// A custom key the workspace has not defined is `unknown_attribute`, not
    /// a value written under a key nothing will ever read.
    #[test]
    fn a_custom_key_the_workspace_has_not_defined_is_refused() {
        let mut system = SystemDoc::create().unwrap();
        let operations = [EditOperation::SetAttribute {
            node_id: NodeId::new().to_storage(),
            expected: String::new(),
            key: "team.effort".into(),
            value: AttributeValue::Number { value: 5.0 },
        }];

        let error = AttrRequests::read(&operations)
            .unwrap()
            .resolve(&mut system, 1)
            .expect_err("an undefined workspace key names nothing");

        assert_eq!(error.code, "unknown_attribute");
    }

    // ------------------------------------ a rejected batch writes nothing (Q41)

    /// One batch, run the way `edit_document` runs one: names resolved on a
    /// **fork** of the system document, the whole batch proved against a fork
    /// of the content document, and only then the table written and the real
    /// pass applied.
    ///
    /// The backend reaches that order through `PendingAttrs`, whose `commit`
    /// is the only door to a write; this is the same three calls in the same
    /// sequence, with no store to dial. What it therefore cannot catch is the
    /// backend calling them in a different order — which is why `commit` is
    /// one method with one caller rather than a step somebody can move.
    fn run_batch(
        doc: &mut WorkspaceDoc,
        inline: &mut InlineContext,
        system: &mut SystemDoc,
        operations: &[EditOperation],
    ) -> Result<(), ToolError> {
        let asked = AttrRequests::read(operations)?;
        let (provisional, _) = asked.resolve_on_fork(system, 1)?;
        inline.attrs = provisional;

        let mut validation = doc.fork_for_read();
        apply_ops(&mut validation, operations, inline)?;

        let (committed, _) = asked.resolve(system, 2)?;
        inline.attrs = committed;
        apply_ops(doc, operations, inline).map(|_| ())
    }

    /// A tag by name, then a priority the model refuses — the batch Q41 was
    /// filed about.
    fn a_tag_then_a_bad_priority(task: NodeId, tag: &str) -> [EditOperation; 2] {
        [
            EditOperation::AddTag {
                node_id: task.to_storage(),
                expected: "Ship it".into(),
                tag: Some(tag.into()),
                tag_id: None,
            },
            EditOperation::SetAttribute {
                node_id: task.to_storage(),
                expected: "Ship it".into(),
                key: "koru.priority".into(),
                // `koru.priority` is a select over four tokens, so a number is
                // refused by the definition rather than by this layer.
                value: AttributeValue::Number { value: 3.0 },
            },
        ]
    }

    /// **Q41, closed.** A batch that names a tag nobody has created and then
    /// fails validation leaves the tag table exactly as it was. The assertion
    /// is on the table, not on the error: the error was never in doubt.
    #[test]
    fn a_rejected_batch_creates_no_tag() {
        let mut system = SystemDoc::create().unwrap();
        let (mut doc, task, mut inline) = a_task_to_annotate();

        let error = run_batch(
            &mut doc,
            &mut inline,
            &mut system,
            &a_tag_then_a_bad_priority(task, "launch"),
        )
        .expect_err("a priority the definition refuses fails the batch");

        assert_eq!(error.code, "attribute_rejected");
        assert!(
            system.tags().is_empty(),
            "a rejected batch left {:?} behind",
            system
                .tags()
                .into_iter()
                .map(|t| t.name)
                .collect::<Vec<_>>()
        );
        assert!(doc.read(task).unwrap().tag_ids().next().is_none());
    }

    /// The other half of the same trade: the batch that succeeds still creates
    /// the tag, **once** — not once per pass — and the node carries the id the
    /// table actually holds rather than the fork's.
    #[test]
    fn the_same_batch_succeeding_creates_the_tag_once() {
        let mut system = SystemDoc::create().unwrap();
        let (mut doc, task, mut inline) = a_task_to_annotate();
        let mut operations = a_tag_then_a_bad_priority(task, "launch");
        operations[1] = EditOperation::SetAttribute {
            node_id: task.to_storage(),
            expected: "Ship it".into(),
            key: "koru.priority".into(),
            value: AttributeValue::Text {
                value: "urgent".into(),
            },
        };

        run_batch(&mut doc, &mut inline, &mut system, &operations).unwrap();

        assert_eq!(system.tags().len(), 1, "the tag was created twice");
        let carried: Vec<TagId> = doc.read(task).unwrap().tag_ids().collect();
        assert_eq!(carried.len(), 1);
        assert_eq!(
            system.tag_entry(carried[0]).map(|entry| entry.name),
            Some("launch".into()),
            "the node carries an id the table does not know — the fork's"
        );
        assert_eq!(
            published_value(&doc, task, "koru.priority"),
            Some(json!({"type":"text", "value":"urgent"}))
        );
    }

    /// A rejected batch must not disturb a tag that was already there either:
    /// resolution happens on a copy, so reuse costs the record nothing.
    #[test]
    fn a_rejected_batch_leaves_an_existing_tag_alone() {
        let mut system = SystemDoc::create().unwrap();
        let existing = system.create_tag("launch", None, 1).unwrap();
        let (mut doc, task, mut inline) = a_task_to_annotate();

        run_batch(
            &mut doc,
            &mut inline,
            &mut system,
            // Mis-cased on purpose: the fold key matches, so this is the reuse
            // path rather than the creation one.
            &a_tag_then_a_bad_priority(task, "LAUNCH"),
        )
        .expect_err("the batch is refused");

        let left: Vec<(TagId, String)> = system
            .tags()
            .into_iter()
            .map(|entry| (entry.id, entry.name))
            .collect();
        assert_eq!(left, vec![(existing, "launch".to_string())]);
    }

    /// A `/`-path creates its parents, and that is a write like any other: it
    /// waits for the batch to be proved (ADR-185, ADR-190 amended).
    #[test]
    fn a_path_creates_its_parents_only_when_the_batch_survives() {
        let names = |system: &SystemDoc| -> Vec<String> {
            system.tags().into_iter().map(|entry| entry.name).collect()
        };

        let mut refused = SystemDoc::create().unwrap();
        let (mut doc, task, mut inline) = a_task_to_annotate();
        run_batch(
            &mut doc,
            &mut inline,
            &mut refused,
            &a_tag_then_a_bad_priority(task, "fun/home"),
        )
        .expect_err("the batch is refused");
        assert!(names(&refused).is_empty(), "a parent outlived its batch");

        let mut kept = SystemDoc::create().unwrap();
        let (mut doc, task, mut inline) = a_task_to_annotate();
        run_batch(
            &mut doc,
            &mut inline,
            &mut kept,
            &[EditOperation::AddTag {
                node_id: task.to_storage(),
                expected: "Ship it".into(),
                tag: Some("fun/home".into()),
                tag_id: None,
            }],
        )
        .unwrap();
        assert_eq!(names(&kept), vec!["fun".to_string(), "fun/home".into()]);
    }

    /// The fork is a copy, not a handle: resolving on one answers the ids the
    /// real table would answer for tags that exist, mints throwaway ones for
    /// tags that do not, and writes to neither.
    #[test]
    fn resolving_on_a_fork_reuses_but_never_writes() {
        let mut system = SystemDoc::create().unwrap();
        let existing = system.create_tag("home", None, 1).unwrap();
        let operations = [
            EditOperation::AddTag {
                node_id: NodeId::new().to_storage(),
                expected: String::new(),
                tag: Some("home".into()),
                tag_id: None,
            },
            EditOperation::AddTag {
                node_id: NodeId::new().to_storage(),
                expected: String::new(),
                tag: Some("away".into()),
                tag_id: None,
            },
        ];

        let (context, created) = AttrRequests::read(&operations)
            .unwrap()
            .resolve_on_fork(&system, 2)
            .unwrap();

        assert_eq!(context.tags.get("home"), Some(&existing));
        assert!(created, "the fork had to mint one, which is what commits");
        assert_eq!(
            system.tags().len(),
            1,
            "the fork wrote through to the real table"
        );
        let provisional = context.tags.get("away").copied().unwrap();
        assert!(
            system.tag_entry(provisional).is_none(),
            "a fork's id must not name a record anybody can see"
        );
    }

    #[test]
    fn the_edit_schema_publishes_every_attribute_operation_and_value_shape() {
        let server = KoruMcp::new(Arc::new(Fake), RequestContext::local());
        let tool = server
            .tool_router
            .list_all()
            .into_iter()
            .find(|tool| tool.name == "edit_document")
            .expect("edit_document tool");
        let schema = serde_json::to_value(&tool.input_schema).expect("JSON schema");
        let encoded = serde_json::to_string(&schema).expect("schema text");

        for operation in ["set_attribute", "clear_attribute", "add_tag", "remove_tag"] {
            assert!(
                encoded.contains(&format!("\"{operation}\"")),
                "missing operation {operation}"
            );
        }
        // The three temporal shapes are three names on the wire, so a tool
        // reading one knows what it has without probing for a zone.
        for shape in [
            "date",
            "datetime_floating",
            "datetime_zoned",
            "text",
            "number",
            "bool",
            "url",
        ] {
            assert!(encoded.contains(&format!("\"{shape}\"")), "missing {shape}");
        }
        assert!(!encoded.contains("$ref"), "value shapes must be inline");
    }

    /// Seeding a body deliberately does not take attribute operations. A tag
    /// resolved for a document that does not exist yet would have to write to
    /// the system document before the create had happened, and the create is
    /// the one call in this surface that replays. Written down rather than
    /// missed — `crates/koru-mcp-server/MCP.md` says the same.
    #[test]
    fn creation_does_not_offer_the_attribute_operations() {
        let server = KoruMcp::new(Arc::new(Fake), RequestContext::local());
        let tool = server
            .tool_router
            .list_all()
            .into_iter()
            .find(|tool| tool.name == "create_document")
            .expect("create_document tool");
        let encoded =
            serde_json::to_string(&serde_json::to_value(&tool.input_schema).unwrap()).unwrap();

        for operation in ["set_attribute", "clear_attribute", "add_tag", "remove_tag"] {
            assert!(
                !encoded.contains(&format!("\"{operation}\"")),
                "seeding published {operation}"
            );
        }
    }

    #[test]
    fn a_concurrent_split_cannot_make_move_target_the_wrong_surviving_half() {
        let mut doc = WorkspaceDoc::create(CoreWorkspaceId::new(), "test").unwrap();
        let root = doc
            .insert(Parent::Root, Node::document("Source").unwrap())
            .unwrap();
        let original = doc
            .insert(Parent::Node(root), Node::paragraph("Japanese").unwrap())
            .unwrap();
        let _new_right_half = doc.split(original, 0).unwrap();
        let context = InlineContext {
            profile: CoreProfileId::new(),
            workspace: CoreWorkspaceId::new(),
            documents: HashMap::new(),
            files: HashMap::new(),
            attrs: AttrContext::default(),
        };

        let error = apply_ops(
            &mut doc,
            &[EditOperation::Move {
                node_id: original.to_storage(),
                expected: "Japanese".into(),
                parent_id: root.to_storage(),
                after_node_id: None,
            }],
            &context,
        )
        .expect_err("the old UUID now names the empty left half");

        assert_eq!(error.code, "precondition_failed");
        assert_eq!(error.details.as_ref().unwrap()["retry"], "read_document");
    }

    #[test]
    fn stale_node_errors_expose_the_complete_uuid_and_a_retry() {
        let id = NodeId::new();
        let error = ToolError::from(koru_core::StoreError::NoSuchNode(id));
        assert_eq!(error.code, "stale_node");
        assert!(error.message.contains(&id.to_storage()));
        assert_eq!(error.details.as_ref().unwrap()["node_id"], id.to_storage());
        assert_eq!(error.details.as_ref().unwrap()["retry"], "read_document");
    }

    #[test]
    fn insert_inline_builds_a_routed_document_pill() {
        let mut doc = WorkspaceDoc::create(CoreWorkspaceId::new(), "test").unwrap();
        let root = doc
            .insert(Parent::Root, Node::document("Source").unwrap())
            .unwrap();
        let paragraph = doc
            .insert(Parent::Node(root), Node::paragraph("héllo").unwrap())
            .unwrap();
        let profile = CoreProfileId::new();
        let workspace = StoreWorkspaceId::new();
        let target = StoreDocumentId::new();
        let context = InlineContext {
            profile,
            workspace: CoreWorkspaceId::from_uuid(workspace.as_uuid()),
            documents: HashMap::from([(target, "Target".into())]),
            files: HashMap::new(),
            attrs: AttrContext::default(),
        };

        apply_ops(
            &mut doc,
            &[EditOperation::InsertInline {
                node_id: paragraph.to_storage(),
                expected: "héllo".into(),
                at_utf8: 3,
                inline: InlineValue::Document {
                    document_id: target.to_storage(),
                    node_id: None,
                    label: None,
                },
            }],
            &context,
        )
        .unwrap();

        let stored = doc.read(paragraph).unwrap();
        assert_eq!(stored.content.as_text(), Some("hé\u{2060}llo"));
        let attr = stored.content.attrs().first().expect("document attribute");
        assert_eq!(attr.role, "document");
        assert_eq!(attr.label.as_deref(), Some("Target"));
        let reference = attr
            .as_document_reference()
            .expect("stable document reference");
        assert_eq!(reference.document.as_uuid(), target.as_uuid());
        assert_eq!(reference.node, None);
        assert_eq!(
            doc.runs(paragraph)
                .unwrap()
                .iter()
                .filter(|run| run.pill.is_some())
                .count(),
            1
        );
    }

    /// The other half of the `@` picker's `#`: an assistant can author the same
    /// deep link a person can.
    #[test]
    fn insert_inline_accepts_a_node_id() {
        let profile = CoreProfileId::new();
        let workspace = StoreWorkspaceId::new();
        let mut doc = WorkspaceDoc::create(CoreWorkspaceId::new(), "test").unwrap();
        let root = doc
            .insert(Parent::Root, Node::document("Source").unwrap())
            .unwrap();
        let paragraph = doc
            .insert(Parent::Node(root), Node::paragraph("héllo").unwrap())
            .unwrap();
        let target = StoreDocumentId::new();
        let block = NodeId::new();
        let context = InlineContext {
            profile,
            workspace: CoreWorkspaceId::from_uuid(workspace.as_uuid()),
            documents: HashMap::from([(target, "Target".into())]),
            files: HashMap::new(),
            attrs: AttrContext::default(),
        };

        apply_ops(
            &mut doc,
            &[EditOperation::InsertInline {
                node_id: paragraph.to_storage(),
                expected: "héllo".into(),
                at_utf8: 3,
                inline: InlineValue::Document {
                    document_id: target.to_storage(),
                    node_id: Some(block.to_storage()),
                    label: None,
                },
            }],
            &context,
        )
        .unwrap();

        let reference = doc
            .read(paragraph)
            .unwrap()
            .content
            .attrs()
            .first()
            .and_then(|attr| attr.as_document_reference())
            .expect("stable document reference");
        assert_eq!(reference.document.as_uuid(), target.as_uuid());
        assert_eq!(reference.node, Some(block));
    }

    /// **Shape is checked, membership is not.** Whether the block lives in that
    /// document needs its CRDT state, which this context has not got -- and an
    /// unresolvable node degrades to opening the document, which a stale
    /// reference already promises. A non-uuid names nothing at all, though, and
    /// refusing it is cheaper than a pill that can never resolve.
    #[test]
    fn insert_inline_rejects_a_node_id_that_is_not_a_uuid() {
        let profile = CoreProfileId::new();
        let workspace = StoreWorkspaceId::new();
        let mut doc = WorkspaceDoc::create(CoreWorkspaceId::new(), "test").unwrap();
        let root = doc
            .insert(Parent::Root, Node::document("Source").unwrap())
            .unwrap();
        let paragraph = doc
            .insert(Parent::Node(root), Node::paragraph("héllo").unwrap())
            .unwrap();
        let target = StoreDocumentId::new();
        let context = InlineContext {
            profile,
            workspace: CoreWorkspaceId::from_uuid(workspace.as_uuid()),
            documents: HashMap::from([(target, "Target".into())]),
            files: HashMap::new(),
            attrs: AttrContext::default(),
        };

        let refused = apply_ops(
            &mut doc,
            &[EditOperation::InsertInline {
                node_id: paragraph.to_storage(),
                expected: "héllo".into(),
                at_utf8: 3,
                inline: InlineValue::Document {
                    document_id: target.to_storage(),
                    node_id: Some("not-a-uuid".into()),
                    label: None,
                },
            }],
            &context,
        );

        assert!(refused.is_err());
    }

    #[test]
    fn insert_inline_builds_a_routed_attachment_pill() {
        let mut doc = WorkspaceDoc::create(CoreWorkspaceId::new(), "test").unwrap();
        let root = doc
            .insert(Parent::Root, Node::document("Source").unwrap())
            .unwrap();
        let paragraph = doc
            .insert(Parent::Node(root), Node::paragraph("").unwrap())
            .unwrap();
        let file = StoreDocumentId::new();
        let context = InlineContext {
            profile: CoreProfileId::new(),
            workspace: CoreWorkspaceId::new(),
            documents: HashMap::new(),
            files: HashMap::from([(file, "report.pdf".into())]),
            attrs: AttrContext::default(),
        };
        apply_ops(
            &mut doc,
            &[EditOperation::InsertInline {
                node_id: paragraph.to_storage(),
                expected: "".into(),
                at_utf8: 0,
                inline: InlineValue::Attachment {
                    file_id: file.to_storage(),
                    label: None,
                },
            }],
            &context,
        )
        .unwrap();
        let node = doc.read(paragraph).unwrap();
        let attr = node.content.attrs().first().unwrap();
        assert_eq!(attr.role, "attachment");
        assert_eq!(attr.label.as_deref(), Some("report.pdf"));
        assert_eq!(attr.as_ref_target().unwrap().node.as_uuid(), file.as_uuid());
    }

    #[test]
    fn insert_inline_rejects_a_non_boundary_utf8_offset() {
        let mut doc = WorkspaceDoc::create(CoreWorkspaceId::new(), "test").unwrap();
        let root = doc
            .insert(Parent::Root, Node::document("Source").unwrap())
            .unwrap();
        let paragraph = doc
            .insert(Parent::Node(root), Node::paragraph("hé").unwrap())
            .unwrap();
        let target = StoreDocumentId::new();
        let context = InlineContext {
            profile: CoreProfileId::new(),
            workspace: CoreWorkspaceId::new(),
            documents: HashMap::from([(target, "Target".into())]),
            files: HashMap::new(),
            attrs: AttrContext::default(),
        };
        let error = apply_ops(
            &mut doc,
            &[EditOperation::InsertInline {
                node_id: paragraph.to_storage(),
                expected: "hé".into(),
                at_utf8: 2,
                inline: InlineValue::Document {
                    document_id: target.to_storage(),
                    node_id: None,
                    label: None,
                },
            }],
            &context,
        )
        .expect_err("the middle of a UTF-8 scalar is not an insertion point");

        assert_eq!(error.code, "invalid_request");
        assert!(error.message.contains("UTF-8 byte boundary"));
    }

    #[test]
    fn replacing_a_subtree_with_a_pill_preserves_its_slot() {
        let mut doc = WorkspaceDoc::create(CoreWorkspaceId::new(), "test").unwrap();
        let root = doc
            .insert(Parent::Root, Node::document("Source").unwrap())
            .unwrap();
        let before = doc
            .insert(Parent::Node(root), Node::paragraph("before").unwrap())
            .unwrap();
        let source = doc
            .insert(Parent::Node(root), Node::paragraph("move me").unwrap())
            .unwrap();
        doc.insert(Parent::Node(source), Node::paragraph("nested").unwrap())
            .unwrap();
        let after = doc
            .insert(Parent::Node(root), Node::paragraph("after").unwrap())
            .unwrap();
        let attr = Attr::labelled("document", AttrValue::Text("Target".into()), "Target");

        let replacement = doc.replace_subtree_with_pill(source, &attr).unwrap();
        assert_eq!(
            doc.children(Parent::Node(root)).unwrap(),
            vec![before, replacement, after]
        );
        assert!(doc.read(source).is_err());
        assert_eq!(doc.read(replacement).unwrap().content.attrs().len(), 1);
    }

    /// The multi-root / existing-target / under-heading fields are additive:
    /// a request written against the original single-subtree contract still
    /// parses, so no existing caller breaks.
    #[test]
    fn an_extract_request_without_the_new_fields_still_parses() {
        let a: ExtractToDocumentRequest = serde_json::from_value(json!({
            "workspace_id": StoreWorkspaceId::new().to_storage(),
            "source_document_id": StoreDocumentId::new().to_storage(),
            "base_revision": "r",
            "source_node_id": NodeId::new().to_storage(),
            "expected": "move me",
            "new_document_title": "Fresh page",
        }))
        .expect("the original shape still parses");
        assert!(a.extra_source_node_ids.is_empty());
        assert!(a.target_document_id.is_none());
        assert!(a.under_node_id.is_none());
        assert_eq!(a.new_document_title.as_deref(), Some("Fresh page"));
    }

    fn schema_contains_required_field(value: &Value, field: &str) -> bool {
        match value {
            Value::Array(values) => values
                .iter()
                .any(|value| schema_contains_required_field(value, field)),
            Value::Object(map) => {
                map.get("required")
                    .and_then(Value::as_array)
                    .is_some_and(|required| required.iter().any(|value| value == field))
                    || map
                        .values()
                        .any(|value| schema_contains_required_field(value, field))
            }
            _ => false,
        }
    }

    // --------------------------------------------- the schema is a promise
    //
    // A published schema is a promise a strict client holds the other side
    // to. Tools used to publish output schemas too, and two of them shipped
    // disagreeing with what the tool returned — `schema_version` a required
    // integer sent as `null`, `unchanged` a boolean sent as a count — each
    // found by a strict client refusing the whole response (ADR-130). Output
    // schemas are no longer published (ADR-433-compacttools); the input
    // schemas are compacted from the Rust types, so what follows checks real
    // requests against what is published, and pins the two values that broke.

    /// The JSON Schema type name for a value, as the schemas we publish use
    /// them. `1.0` is a `number` and not an `integer`, which is the distinction
    /// that matters.
    fn json_type(value: &Value) -> &'static str {
        match value {
            Value::Null => "null",
            Value::Bool(_) => "boolean",
            Value::Number(number) => {
                if number.is_i64() || number.is_u64() {
                    "integer"
                } else {
                    "number"
                }
            }
            Value::String(_) => "string",
            Value::Array(_) => "array",
            Value::Object(_) => "object",
        }
    }

    /// Check a value against the slice of JSON Schema we publish:
    /// `type` (one name or a union), `required`, `properties`, `items`, and the
    /// `anyOf`/`oneOf` an optional composite generates. Deliberately small —
    /// a validator crate for a handful of flat object schemas would be a dependency
    /// bought to re-find a mismatch this catches in forty lines.
    fn violations(schema: &Value, value: &Value, path: &str, out: &mut Vec<String>) {
        // `true` and `false` are legal schemas. Neither constrains a field we
        // publish, and `Vec<Value>` generates the first as its `items`.
        let Some(schema) = schema.as_object() else {
            return;
        };
        if let Some(branches) = schema
            .get("anyOf")
            .or_else(|| schema.get("oneOf"))
            .and_then(Value::as_array)
        {
            let matched = branches.iter().any(|branch| {
                let mut branch_out = Vec::new();
                violations(branch, value, path, &mut branch_out);
                branch_out.is_empty()
            });
            if !matched {
                out.push(format!(
                    "{path} is {} and matches no branch",
                    json_type(value)
                ));
            }
            // Sibling constraints still apply when a type union is spelled
            // with anyOf rather than an array-valued type.
        }
        if let Some(declared) = schema.get("type") {
            let allowed: Vec<&str> = match declared {
                Value::String(one) => vec![one.as_str()],
                Value::Array(many) => many.iter().filter_map(Value::as_str).collect(),
                _ => Vec::new(),
            };
            let found = json_type(value);
            let ok = allowed.is_empty()
                || allowed
                    .iter()
                    .any(|name| *name == found || (*name == "number" && found == "integer"));
            if !ok {
                out.push(format!("{path} is {found}, published as {declared}"));
                return;
            }
        }
        if let Some(object) = value.as_object() {
            for name in schema
                .get("required")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                if !object.contains_key(name) {
                    out.push(format!("{path}/{name} is required and absent"));
                }
            }
            if let Some(properties) = schema.get("properties").and_then(Value::as_object) {
                for (name, member) in object {
                    if let Some(member_schema) = properties.get(name) {
                        violations(member_schema, member, &format!("{path}/{name}"), out);
                    }
                }
            }
        }
        if let (Some(items), Some(schema_for_items)) = (value.as_array(), schema.get("items")) {
            for (index, item) in items.iter().enumerate() {
                violations(schema_for_items, item, &format!("{path}/{index}"), out);
            }
        }
    }

    #[test]
    fn schema_validation_checks_constraints_beside_a_type_union() {
        let schema = json!({
            "anyOf": [{"type": "object"}, {"type": "null"}],
            "properties": {"value": {"type": "string"}},
            "required": ["value"]
        });
        for (value, valid) in [
            (Value::Null, true),
            (json!({"value": "text"}), true),
            (json!({}), false),
            (json!({"value": 3}), false),
        ] {
            let mut errors = Vec::new();
            violations(&schema, &value, "$", &mut errors);
            assert_eq!(errors.is_empty(), valid, "{value}: {errors:?}");
        }
    }

    /// A document as the store makes one: an **empty** `LoroDoc` the app seeds
    /// nodes into, so `WorkspaceDoc::create` never ran and it carries no schema
    /// marker. Building it any other way is what hid the null for a release.
    fn a_store_shaped_document() -> (WorkspaceDoc, NodeId, NodeId) {
        let empty = loro::LoroDoc::new();
        let mut doc =
            WorkspaceDoc::from_snapshot(&empty.export(loro::ExportMode::Snapshot).unwrap())
                .unwrap();
        assert_eq!(doc.schema_version(), None, "the case that broke");
        let root = doc
            .insert(Parent::Root, Node::document("会議メモ").unwrap())
            .unwrap();
        let line = doc
            .insert(Parent::Node(root), Node::paragraph("First line").unwrap())
            .unwrap();
        (doc, root, line)
    }

    /// What the backend really answers with, per tool. The values come from the
    /// Store and model types and from the two projection functions; only the
    /// one-line envelope is repeated, and a tool with no entry here fails
    /// rather than being skipped.
    fn a_task_attribute(
        role: &str,
        kind: &str,
        value: &str,
        zone: Option<&str>,
    ) -> koru_store_wire::attributes::AttributeRowValue {
        koru_store_wire::attributes::AttributeRowValue {
            id: NodeId::new().to_storage(),
            role: role.to_owned(),
            kind: kind.to_owned(),
            value: value.to_owned(),
            zone: zone.map(str::to_owned),
            label: None,
        }
    }

    /// A page as the store answers one: two rows, one dated and prioritised and
    /// in a list, one carrying nothing but its marker.
    fn a_task_page() -> TaskQueryResponse {
        let workspace = StoreWorkspaceId::new();
        let document = StoreDocumentId::new();
        let row = |title: &str, attributes| koru_store_wire::tasks::TaskRow {
            workspace,
            document,
            node: NodeId::new().to_storage(),
            task: format!(
                "task:{}:{}:{}",
                workspace.to_storage(),
                document.to_storage(),
                NodeId::new().to_storage()
            ),
            node_kind: "paragraph".into(),
            lifecycle: "open".into(),
            document_trashed: false,
            in_trash: false,
            breadcrumb: "Спецификации / 会議録".into(),
            title: title.into(),
            attributes,
            bucket: None,
        };
        TaskQueryResponse {
            rows: vec![
                row(
                    "Ship the report",
                    vec![
                        a_task_attribute(
                            koru_core::attributes::KEY_DUE,
                            "date",
                            "2026-09-04",
                            None,
                        ),
                        a_task_attribute(koru_core::attributes::KEY_PRIORITY, "text", "high", None),
                        a_task_attribute(
                            koru_core::attributes::KEY_LIST,
                            "text",
                            "01931f00-0000-4000-8000-00000000000a",
                            None,
                        ),
                    ],
                ),
                row("Undated but marked", Vec::new()),
            ],
            definitions: Vec::new(),
            tags: Vec::new(),
            groups: Vec::new(),
            projected: true,
            updating_workspaces: Vec::new(),
            limit: 100,
            next_after: None,
            restarted: false,
            covered: None,
        }
    }

    /// **A `due` read here goes straight back into `set_attribute`.** The read
    /// model keeps a flat `(kind, value, zone)` triple and the edit door takes
    /// the three temporal shapes; if this mapping drifts, an agent that lists a
    /// task and moves its deadline has to invent a fourth spelling of a date.
    #[test]
    fn a_listed_due_is_the_shape_the_edit_door_accepts() {
        assert_eq!(
            task_due_json(&a_task_attribute("koru.due", "date", "2026-09-04", None)),
            json!({"type":"date", "value":"2026-09-04"})
        );
        assert_eq!(
            task_due_json(&a_task_attribute(
                "koru.due",
                "datetime_floating",
                "2026-09-04T09:30:00",
                None
            )),
            json!({"type":"datetime_floating", "wall":"2026-09-04T09:30:00"})
        );
        assert_eq!(
            task_due_json(&a_task_attribute(
                "koru.due",
                "datetime_zoned",
                "1788998400000",
                Some("Europe/Zurich")
            )),
            json!({"type":"datetime_zoned", "instant_ms":1_788_998_400_000_i64,
                   "timezone":"Europe/Zurich"}),
            "the instant is a number here, as it is everywhere else in this surface"
        );
    }

    /// A row with no deadline, no priority and no list publishes those as
    /// **absent**, not as empty strings — a marked task needs no date, and
    /// `""` would read as a value somebody wrote.
    #[test]
    fn a_task_carrying_nothing_reports_nothing_rather_than_blanks() {
        let page = task_page_json(a_task_page());
        let bare = &page["tasks"][1];
        assert!(bare["due"].is_null(), "{bare}");
        assert!(bare["priority"].is_null(), "{bare}");
        assert!(bare["list"].is_null(), "{bare}");
        assert_eq!(bare["lifecycle"], "open");

        let full = &page["tasks"][0];
        assert_eq!(full["due"], json!({"type":"date", "value":"2026-09-04"}));
        assert_eq!(full["priority"], "high");
        assert_eq!(full["list"], "01931f00-0000-4000-8000-00000000000a");
        // The triple is spelled out beside the reference, or every follow-up
        // call would begin by parsing the `task:` string.
        assert!(full["workspace_id"].is_string() && full["document_id"].is_string());
        assert!(full["node_id"].is_string());
        assert!(
            full["task"].as_str().unwrap().starts_with("task:"),
            "{full}"
        );
    }

    /// The house rule, on this tool too: a misspelled filter is refused rather
    /// than silently ignored, because an ignored `min_priority` answers a
    /// question nobody asked and looks like an answer.
    #[test]
    fn list_tasks_arguments_reject_unknown_fields() {
        let error = serde_json::from_value::<ListTasksRequest>(json!({
            "workspace_ids": [],
            "minimum_priority": "high"
        }))
        .expect_err("an unknown filter must not be discarded");
        assert!(
            error
                .to_string()
                .contains("unknown field `minimum_priority`"),
            "{error}"
        );
    }

    /// Absence is the useful default all the way down: open tasks, soonest
    /// first, live only, page one.
    #[test]
    fn list_tasks_defaults_to_what_is_outstanding() {
        let request: ListTasksRequest = serde_json::from_value(json!({})).expect("an empty query");
        assert_eq!(request.lifecycle, TaskLifecycleFilter::Open);
        assert_eq!(request.sort, TaskSort::Due);
        assert!(!request.include_trashed);
        assert!(request.workspace_ids.is_empty());
        assert!(request.limit.is_none() && request.cursor.is_none());
    }

    /// A principal with no reachable workspace is answered in **this** tool's
    /// shape. It used to be answered in the search tool's, because one function
    /// built the empty page for every scoped tool: a client would have read
    /// `hits` where it published `tasks` and found no list at all.
    #[test]
    fn an_unreachable_scope_answers_an_empty_task_page_not_an_empty_search() {
        let backend = Arc::new(RecordingFake::default());
        let executor = WorkspaceToolExecutor::new(backend.clone());
        let context = RequestContext::selected(
            "local",
            "koru-ai",
            [Scope::ReadDocuments],
            [StoreWorkspaceId::new()],
        );
        let answer = executor
            .invoke(
                &context,
                "list_tasks",
                json!({"workspace_ids":[StoreWorkspaceId::new().to_storage()]}),
            )
            .expect("an empty page, not a refusal");
        assert_eq!(answer, empty_task_page());
        assert!(
            answer["tasks"].as_array().is_some_and(|t| t.is_empty()),
            "the envelope is named `tasks`: {answer}"
        );
        assert!(
            backend.calls.lock().unwrap().is_empty(),
            "and the backend was never asked"
        );
    }

    /// One of every operation, as a caller would send it.
    fn every_edit_operation() -> Vec<EditOperation> {
        let id = || NodeId::new().to_storage();
        let expected = || "Now".to_owned();
        let value = |value: AttributeValue| EditOperation::SetAttribute {
            node_id: id(),
            expected: expected(),
            key: "koru.due".into(),
            value,
        };
        vec![
            EditOperation::ReplaceText {
                node_id: id(),
                expected: expected(),
                text: "Later".into(),
            },
            EditOperation::InsertInline {
                node_id: id(),
                expected: expected(),
                at_utf8: 3,
                inline: InlineValue::Document {
                    document_id: StoreDocumentId::new().to_storage(),
                    node_id: Some(id()),
                    label: None,
                },
            },
            EditOperation::InsertInline {
                node_id: id(),
                expected: expected(),
                at_utf8: 0,
                inline: InlineValue::Attachment {
                    file_id: StoreDocumentId::new().to_storage(),
                    label: Some("diagram.png".into()),
                },
            },
            EditOperation::Insert {
                node_id: Some(id()),
                parent_id: id(),
                after_node_id: None,
                kind: InsertKind::Task,
                text: "New".into(),
            },
            EditOperation::Move {
                node_id: id(),
                expected: expected(),
                parent_id: id(),
                after_node_id: Some(id()),
            },
            EditOperation::Remove {
                node_id: id(),
                expected: expected(),
            },
            EditOperation::SetDone {
                node_id: id(),
                expected: expected(),
                done: true,
            },
            EditOperation::SetLanguage {
                node_id: id(),
                expected: expected(),
                language: None,
            },
            EditOperation::SetCalloutLook {
                node_id: id(),
                expected: expected(),
                icon: Some(Some("⚠️".into())),
                color: Some(Some("red".into())),
            },
            // `null` restores the default and must pass the published schema.
            EditOperation::SetCalloutLook {
                node_id: id(),
                expected: expected(),
                icon: Some(None),
                color: None,
            },
            value(AttributeValue::Date {
                value: "2026-09-04".into(),
            }),
            value(AttributeValue::DatetimeFloating {
                wall: "2026-09-04T09:30:00".into(),
            }),
            value(AttributeValue::DatetimeZoned {
                instant_ms: 1_788_998_400_000,
                timezone: "Europe/Zurich".into(),
            }),
            value(AttributeValue::Text {
                value: "high".into(),
            }),
            value(AttributeValue::Number { value: 2.5 }),
            value(AttributeValue::Bool { value: true }),
            value(AttributeValue::Url {
                value: "https://koru.do".into(),
            }),
            EditOperation::ClearAttribute {
                node_id: id(),
                expected: expected(),
                key: "koru.due".into(),
            },
            EditOperation::AddTag {
                node_id: id(),
                expected: expected(),
                tag: Some("fun/home".into()),
                tag_id: None,
            },
            EditOperation::RemoveTag {
                node_id: id(),
                expected: expected(),
                tag: None,
                tag_id: Some(uuid::Uuid::new_v4().to_string()),
            },
            EditOperation::SetMark {
                node_id: id(),
                expected: expected(),
                start_utf8: 0,
                end_utf8: 3,
                mark: MarkName::Bold,
                on: true,
            },
            EditOperation::SetHeading {
                node_id: id(),
                expected: expected(),
                heading: Some(2),
            },
            EditOperation::SetHighlight {
                node_id: id(),
                expected: expected(),
                start_utf8: 0,
                end_utf8: 3,
                highlight: Some("yellow".into()),
            },
            EditOperation::SetAlign {
                node_id: id(),
                expected: expected(),
                align: AlignName::Center,
            },
        ]
    }

    fn published_input_schema(tool: &str) -> Value {
        let server = KoruMcp::new(Arc::new(Fake), RequestContext::local());
        let tool = server
            .tool_router
            .list_all()
            .into_iter()
            .find(|candidate| candidate.name == tool)
            .expect("a published tool");
        Value::Object(tool.input_schema.as_ref().clone())
    }

    /// A union flattened for publication must still accept every real shape:
    /// `value` is a string, a number or a boolean by variant, and a merge that
    /// kept only the first would refuse two of them in a strict client.
    #[test]
    fn every_operation_fits_the_published_input_schema() {
        let edit = published_input_schema("edit_document");
        let operations = every_edit_operation();
        let request = json!({
            "workspace_id": StoreWorkspaceId::new().to_storage(),
            "document_id": StoreDocumentId::new().to_storage(),
            "base_revision": "00",
            "operations": operations,
        });
        let mut out = Vec::new();
        violations(&edit, &request, "edit_document", &mut out);
        assert!(out.is_empty(), "{}", out.join("; "));
        let published = edit["properties"]["operations"]["items"]["properties"]["op"]["enum"]
            .as_array()
            .expect("the op enum")
            .len();
        let sent: HashSet<_> = operations
            .iter()
            .map(|op| serde_json::to_value(op).unwrap()["op"].clone())
            .collect();
        assert_eq!(sent.len(), published, "a sample for every published op");

        let create = published_input_schema("create_document");
        let root = NodeId::new().to_storage();
        let first = NodeId::new().to_storage();
        let seed = vec![
            InitialOperation::Insert {
                node_id: Some(first.clone()),
                parent_id: root.clone(),
                after_node_id: None,
                kind: InsertKind::Code,
                text: "fn main() {}".into(),
            },
            InitialOperation::InsertInline {
                node_id: first.clone(),
                expected: "fn main() {}".into(),
                at_utf8: 0,
                inline: InlineValue::Document {
                    document_id: StoreDocumentId::new().to_storage(),
                    node_id: None,
                    label: None,
                },
            },
            InitialOperation::SetDone {
                node_id: first.clone(),
                expected: "fn main() {}".into(),
                done: false,
            },
            InitialOperation::SetLanguage {
                node_id: first.clone(),
                expected: "fn main() {}".into(),
                language: Some("rust".into()),
            },
            InitialOperation::SetMark {
                node_id: first.clone(),
                expected: "fn main() {}".into(),
                start_utf8: 0,
                end_utf8: 2,
                mark: MarkName::Code,
                on: true,
            },
            InitialOperation::SetCalloutLook {
                node_id: first,
                expected: String::new(),
                icon: Some(Some("🔥".into())),
                color: Some(None),
            },
        ];
        let request = json!({
            "workspace_id": StoreWorkspaceId::new().to_storage(),
            "title": "Seeded",
            "root_node_id": root,
            "initial_operations": seed,
        });
        out.clear();
        violations(&create, &request, "create_document", &mut out);
        assert!(out.is_empty(), "{}", out.join("; "));
    }

    /// The comparison of a real edit, through `diff_json` itself.
    fn a_real_comparison() -> Value {
        let (mut doc, root, line) = a_store_shaped_document();
        let before = doc.export_snapshot().unwrap();
        doc.set_text(line, "First line, rewritten").unwrap();
        doc.insert(Parent::Node(root), Node::paragraph("Added").unwrap())
            .unwrap();
        let after = doc.export_snapshot().unwrap();
        let diff = koru_history::compare(
            &koru_history::SemanticDocument::from_snapshot(&before).unwrap(),
            &koru_history::SemanticDocument::from_snapshot(&after).unwrap(),
        );
        assert!(diff.unchanged > 0 && !diff.changes.is_empty());
        diff_json(&diff)
    }

    /// The checker is only worth having if it fails, and both shipped bugs are
    /// shapes it has to reject: a `null` where an integer was promised, and a
    /// count where a boolean was.
    #[test]
    fn the_schema_checker_rejects_the_two_shapes_that_shipped() {
        let integer = json!({
            "type": "object",
            "required": ["schema_version"],
            "properties": { "schema_version": { "type": "integer" } }
        });
        let mut out = Vec::new();
        violations(
            &integer,
            &json!({ "schema_version": null }),
            "read",
            &mut out,
        );
        assert_eq!(out.len(), 1, "{out:?}");
        assert!(out[0].contains("is null, published as"), "{out:?}");

        out.clear();
        violations(&integer, &json!({}), "read", &mut out);
        assert!(out[0].contains("required and absent"), "{out:?}");

        out.clear();
        let boolean = json!({
            "type": "object",
            "properties": { "unchanged": { "type": "boolean" } }
        });
        violations(&boolean, &json!({ "unchanged": 12 }), "compare", &mut out);
        assert_eq!(out.len(), 1, "{out:?}");

        out.clear();
        violations(&boolean, &json!({ "unchanged": true }), "compare", &mut out);
        assert!(out.is_empty(), "{out:?}");
    }

    /// The comparison result names a count, and says so. A field called
    /// `unchanged` holding `217` reads as a flag to whatever is choosing the
    /// next tool call, which is the audience.
    #[test]
    fn a_comparison_reports_how_many_nodes_are_untouched() {
        let compared = a_real_comparison();
        assert!(compared["unchanged_nodes"].is_u64(), "{compared}");
        assert!(compared.get("unchanged").is_none(), "{compared}");
        assert!(
            compared["changes"]
                .as_array()
                .is_some_and(|c| !c.is_empty())
        );
    }

    /// The whole tool failed on the absence of one field's value, so the value
    /// itself is worth pinning: a document with no marker reads as version 1.
    #[test]
    fn a_document_the_store_made_reads_back_with_a_schema_version() {
        let (doc, _, _) = a_store_shaped_document();
        let read = document_json(StoreDocumentId::new(), &doc).unwrap();
        assert_eq!(read["schema_version"], json!(1));

        // And one that *does* record a version reports that, not the fallback:
        // the projection answers what the document says.
        let mut created = WorkspaceDoc::create(CoreWorkspaceId::new(), "test").unwrap();
        created
            .insert(Parent::Root, Node::document("Marked").unwrap())
            .unwrap();
        assert_eq!(
            document_json(StoreDocumentId::new(), &created).unwrap()["schema_version"],
            json!(koru_core::schema::SCHEMA_VERSION)
        );
    }

    #[tokio::test]
    async fn a_standard_stdio_client_discovers_tools_and_the_model_resource() {
        use rmcp::ServiceExt;

        let (server_transport, client_transport) = tokio::io::duplex(64 * 1024);
        // Deliberately use a backend that returns an array. The server must
        // repair it before the result crosses the real MCP transport.
        let server = KoruMcp::new(Arc::new(ArrayFake), RequestContext::local());
        let server_task = tokio::spawn(async move { server.serve(server_transport).await });
        let client = ().serve(client_transport).await.expect("MCP initialize handshake");
        let tools = client
            .peer()
            .list_all_tools()
            .await
            .expect("tools/list over stdio");

        assert_eq!(tools.len(), 44);
        assert!(
            tools
                .iter()
                .any(|tool| tool.name == "restore_document_version")
        );

        let result = client
            .peer()
            .call_tool(rmcp::model::CallToolRequestParams::new("list_workspaces"))
            .await
            .expect("tools/call over stdio");
        assert!(matches!(result.structured_content, Some(Value::Object(_))));

        let resources = client
            .peer()
            .list_resources(None)
            .await
            .expect("resources/list over stdio");
        let uris: Vec<_> = resources
            .resources
            .iter()
            .map(|resource| resource.uri.as_str())
            .collect();
        assert_eq!(
            uris,
            [
                ESSENTIALS_RESOURCE_URI,
                MODEL_RESOURCE_URI,
                apps::document_view_uri()
            ]
        );
        assert_eq!(
            resources.resources[0].mime_type.as_deref(),
            Some(MODEL_DOCUMENT_MIME)
        );

        let resource = client
            .peer()
            .read_resource(ReadResourceRequestParams::new(MODEL_RESOURCE_URI))
            .await
            .expect("resources/read over stdio");
        let resource_json = serde_json::to_value(resource.contents).expect("resource JSON");
        assert_eq!(resource_json[0]["uri"], MODEL_RESOURCE_URI);
        assert_eq!(resource_json[0]["mimeType"], MODEL_DOCUMENT_MIME);
        // The model resource is the contents, never the whole contract.
        let contents = resource_json[0]["text"].as_str().unwrap_or_default();
        assert!(contents.contains("`diagrams`"), "{contents}");
        assert!(!contents.contains("# MCP semantics"), "{contents}");

        let templates = client
            .peer()
            .list_resource_templates(None)
            .await
            .expect("resources/templates/list over stdio");
        assert_eq!(
            templates.resource_templates[0].uri_template,
            "koru://docs/model/{section}"
        );
        // The section an agent writing a diagram reads reaches it over the
        // wire, not only from the checked-out file.
        let section = client
            .peer()
            .read_resource(ReadResourceRequestParams::new("koru://docs/model/diagrams"))
            .await
            .expect("one section over resources/read");
        let section_json = serde_json::to_value(section.contents).expect("resource JSON");
        assert_eq!(section_json[0]["uri"], "koru://docs/model/diagrams");
        assert!(
            section_json[0]["text"]
                .as_str()
                .is_some_and(|text| text.starts_with("## Diagrams"))
        );
        let unknown = client
            .peer()
            .read_resource(ReadResourceRequestParams::new(
                "koru://docs/model/no-such-section",
            ))
            .await
            .expect_err("an unknown section must fail");
        assert!(unknown.to_string().contains("no section"), "{unknown}");

        let documentation = client
            .peer()
            .call_tool(
                rmcp::model::CallToolRequestParams::new("get_documentation").with_arguments(
                    serde_json::from_value(json!({ "uri": MODEL_RESOURCE_URI }))
                        .expect("arguments object"),
                ),
            )
            .await
            .expect("documentation fallback over stdio");
        assert_eq!(
            documentation
                .structured_content
                .as_ref()
                .and_then(|value| value["uri"].as_str()),
            Some(MODEL_RESOURCE_URI)
        );

        let missing = client
            .peer()
            .read_resource(ReadResourceRequestParams::new("koru://docs/missing"))
            .await
            .expect_err("unknown resources must fail");
        assert!(missing.to_string().contains("not found"));

        client.cancel().await.expect("close MCP client");
        server_task.abort();
    }

    // ------------------------------------------------------ file notes, in memory
    //
    // The note surface runs the real backend paths — manifest entries,
    // snapshots, durable update application — against an in-memory
    // `EmbeddedStore`, so these tests dial nothing and touch no disk. The fake
    // mirrors the store's contract (idempotency, files-only refusal, an empty
    // note at creation, a history marker that keeps the document as it stood);
    // it is not the thing under test — the filters and the wiring in
    // `LocalBackend` are.

    use crate::test_support::MemoryStore;

    /// The document view's wait (`apps`): a revision the document has left
    /// is answered at once with the one it is at; and a host with no room to
    /// wait in says so, rather than answering "unchanged" forever.
    #[test]
    fn watch_document_answers_a_revision_the_document_has_left() {
        let store = MemoryStore::new();
        let document = store.add_document("page", "Notes", "Before");
        let executor = WorkspaceToolExecutor::new(Arc::new(store.backend()));
        let context = RequestContext::local();
        let (current, _) = store.stored(document);
        let watch = |revision: &str| {
            executor.invoke(
                &context,
                apps::WATCH_DOCUMENT,
                json!({
                    "workspace_id": store.workspace.to_storage(),
                    "document_id": document.to_storage(),
                    "revision": revision,
                }),
            )
        };

        let moved = watch("00").unwrap();
        assert_eq!(moved["changed"], true);
        assert_eq!(moved["revision"], current.as_str());

        assert_eq!(watch(&current).unwrap_err().code, "tool_not_available");
    }

    /// The document view's image tool (`apps`): one image block's bytes, as
    /// stored when small and scaled when not; anything that is not an image
    /// block is refused, and so is a document the read tools refuse.
    #[test]
    fn read_image_answers_an_image_block_scaled_for_a_view() {
        fn png(width: u32, height: u32) -> Vec<u8> {
            let mut bytes = Vec::new();
            image::RgbImage::from_fn(width, height, |x, y| {
                image::Rgb([
                    (x % 251) as u8,
                    (y % 241) as u8,
                    ((x * 7 + y * 13) % 239) as u8,
                ])
            })
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Png,
            )
            .expect("png");
            bytes
        }
        use base64::Engine as _;
        let decode = |answer: &Value| {
            base64::engine::general_purpose::STANDARD
                .decode(answer["base64"].as_str().expect("the bytes"))
                .expect("base64")
        };

        let store = MemoryStore::new();
        let document = store.add_document("page", "Photos", "Before");
        let small = png(40, 30);
        let small_id = store.add_image_block(document, "aa01", small.clone());
        let large = png(2600, 1300);
        assert!(
            large.len() > 256 * 1024,
            "the large fixture is {} bytes",
            large.len()
        );
        let large_id = store.add_image_block(document, "aa02", large);
        let executor = WorkspaceToolExecutor::new(Arc::new(store.backend()));
        let context = RequestContext::local();
        let read = |node: String| {
            executor.invoke(
                &context,
                apps::READ_IMAGE,
                json!({
                    "workspace_id": store.workspace.to_storage(),
                    "document_id": document.to_storage(),
                    "node_id": node,
                }),
            )
        };

        let as_stored = read(small_id.to_storage()).unwrap();
        assert_eq!(as_stored["mime"], "image/png");
        assert_eq!(
            (as_stored["width"].clone(), as_stored["height"].clone()),
            (json!(40), json!(30))
        );
        assert_eq!(
            decode(&as_stored),
            small,
            "a small image is sent as it is stored"
        );

        let scaled = read(large_id.to_storage()).unwrap();
        assert_eq!(scaled["mime"], "image/jpeg", "no transparency, so JPEG");
        assert_eq!(
            (scaled["width"].clone(), scaled["height"].clone()),
            (json!(1280), json!(640))
        );
        let bytes = decode(&scaled);
        let shown = image::load_from_memory(&bytes).expect("the preview decodes");
        assert_eq!((shown.width(), shown.height()), (1280, 640));

        // As a host is answered it: an image content block, and no bytes in
        // the structured content.
        let presented = apps::present(
            apps::READ_IMAGE,
            &json!({}),
            CallToolResult::structured(as_stored),
        );
        let wire = serde_json::to_value(&presented).expect("result JSON");
        assert_eq!(wire["content"][0]["type"], "image");
        assert_eq!(wire["content"][0]["mimeType"], "image/png");
        assert!(
            wire["content"][0]["data"]
                .as_str()
                .is_some_and(|data| !data.is_empty())
        );
        assert!(wire["structuredContent"].get("base64").is_none());
        assert_eq!(wire["structuredContent"]["width"], 40);

        // A block that is not an image, a node that is not there, and a
        // document the read tools refuse.
        let (_, line) = store.stored(document);
        assert_eq!(read(line.to_storage()).unwrap_err().code, "invalid_request");
        assert_eq!(
            read(NodeId::new().to_storage()).unwrap_err().code,
            "stale_node"
        );
        let file = store.add_file("scan.png", "image/png");
        let refused = executor
            .invoke(
                &context,
                apps::READ_IMAGE,
                json!({
                    "workspace_id": store.workspace.to_storage(),
                    "document_id": file.to_storage(),
                    "node_id": small_id.to_storage(),
                }),
            )
            .unwrap_err();
        assert_eq!(refused.code, "invalid_request");
    }

    /// One canned search hit; only the manifest kind it claims to live in
    /// varies, because `document_kind` is the whole of the admission rule.
    fn a_search_hit(document_kind: &str) -> koru_store_wire::search::SearchHit {
        koru_store_wire::search::SearchHit {
            workspace: StoreWorkspaceId::new().to_storage(),
            workspace_name: "Notes".into(),
            document: Some(StoreDocumentId::new().to_storage()),
            node: Some(NodeId::new().to_storage()),
            document_kind: document_kind.into(),
            mime: None,
            kind: "paragraph".into(),
            field: "body".into(),
            title: "A note".into(),
            breadcrumb: "Notes / A note".into(),
            breadcrumb_spans: Vec::new(),
            snippet: "the remembered detail".into(),
            spans: Vec::new(),
            lifecycle: koru_store_wire::search::Lifecycle::Live,
            trashed_at: None,
            trashed_by: None,
            score: 1.0,
            observed_modified_at_ms: None,
            workspace_last_used_at_ms: None,
            page: None,
            picture_name: None,
            list: None,
            task: None,
        }
    }

    /// **An embedded host answers `list_tasks`** through its port — Koru AI
    /// and a hosted replica used to be refused `tasks_unavailable` here — with
    /// the executor's workspace grant written into the query, as for search.
    #[test]
    fn an_embedded_host_answers_list_tasks_through_its_port() {
        let store = MemoryStore::new();
        let executor = WorkspaceToolExecutor::new(Arc::new(store.backend()));
        let context = RequestContext::selected(
            "local",
            "koru-ai",
            [Scope::ReadDocuments],
            [store.workspace],
        );
        let page = executor
            .invoke(&context, "list_tasks", json!({}))
            .expect("the port answers rather than refusing");
        assert_eq!(page["tasks"], json!([]));
        assert_eq!(page["restarted"], json!(false));
        let asked = store.task_queries.lock().unwrap();
        assert_eq!(asked.len(), 1);
        assert_eq!(asked[0].workspaces, vec![store.workspace]);
    }

    /// `list_files`, `search_files` and `get_file` all build their answer
    /// through `file_json`, so one path proves all three reveal the link — and
    /// that a file without a note says `null` rather than omitting the key.
    #[test]
    fn a_files_payload_carries_its_note_id() {
        let store = MemoryStore::new();
        let file = store.add_file("diagram.png", "image/png");
        let backend = store.backend();
        let context = RequestContext::local();
        let workspace_id = store.workspace.to_storage();

        let before = backend
            .invoke(
                &context,
                "get_file",
                json!({"workspace_id": workspace_id, "file_id": file.to_storage()}),
            )
            .unwrap();
        assert_eq!(before["note_id"], Value::Null);

        let ensured = backend
            .invoke(
                &context,
                "ensure_file_note",
                json!({"workspace_id": workspace_id, "file_id": file.to_storage()}),
            )
            .unwrap();
        let note = ensured["note_id"].as_str().unwrap();

        let listed = backend
            .invoke(
                &context,
                "list_files",
                json!({"workspace_id": workspace_id}),
            )
            .unwrap();
        assert_eq!(listed["files"][0]["note_id"], note, "list_files");
        let fetched = backend
            .invoke(
                &context,
                "get_file",
                json!({"workspace_id": workspace_id, "file_id": file.to_storage()}),
            )
            .unwrap();
        assert_eq!(fetched["note_id"], note, "get_file");
        // And the note stays out of the page listing — discoverable through
        // its file, never as a document of its own.
        let pages = backend
            .invoke(
                &context,
                "list_documents",
                json!({"workspace_id": workspace_id}),
            )
            .unwrap();
        assert!(
            !pages["documents"]
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| entry["id"] == note),
            "a note must not appear in list_documents"
        );
    }

    /// `ensure_file_note` answers *Add note* and *Open note* with the same
    /// call: created once, replayed afterwards, and a non-file is the store's
    /// refusal surfacing as the tool's error.
    #[test]
    fn ensure_file_note_creates_once_replays_and_refuses_a_page() {
        let store = MemoryStore::new();
        let file = store.add_file("diagram.png", "image/png");
        let page = store.add_page("Not a file");
        let backend = store.backend();
        let context = RequestContext::local();
        let workspace_id = store.workspace.to_storage();

        let first = backend
            .invoke(
                &context,
                "ensure_file_note",
                json!({"workspace_id": workspace_id, "file_id": file.to_storage()}),
            )
            .unwrap();
        assert_eq!(first["created"], true);
        let again = backend
            .invoke(
                &context,
                "ensure_file_note",
                json!({"workspace_id": workspace_id, "file_id": file.to_storage()}),
            )
            .unwrap();
        assert_eq!(again["created"], false);
        assert_eq!(again["note_id"], first["note_id"]);

        let refused = backend
            .invoke(
                &context,
                "ensure_file_note",
                json!({"workspace_id": workspace_id, "file_id": page.to_storage()}),
            )
            .unwrap_err();
        assert_eq!(refused.code, "invalid_request");
        assert!(refused.message.contains("a file"), "{refused}");
    }

    /// The tool needs the edit scope even though a replay writes nothing —
    /// *this* call cannot know which it will be.
    #[test]
    fn ensuring_a_note_requires_the_edit_scope() {
        let workspace = StoreWorkspaceId::new();
        let backend = Arc::new(RecordingFake::default());
        let executor = WorkspaceToolExecutor::new(backend.clone());
        let context =
            RequestContext::selected("local", "koru-ai", [Scope::ReadDocuments], [workspace]);

        let error = executor
            .invoke(
                &context,
                "ensure_file_note",
                json!({
                    "workspace_id": workspace.to_storage(),
                    "file_id": StoreDocumentId::new().to_storage(),
                }),
            )
            .unwrap_err();
        assert_eq!(error.code, "permission_denied");
        assert!(backend.calls.lock().unwrap().is_empty());
    }

    /// The advertised contract: edit-scoped, idempotent, not destructive, with
    /// the file as its only target beside the workspace.
    #[test]
    fn ensure_file_note_is_advertised_with_its_schema_and_safety() {
        let policy = tool_policy("ensure_file_note").expect("a policy");
        assert_eq!(policy.scope, Some(Scope::EditDocuments));
        assert!(matches!(policy.workspace, WorkspaceTarget::One));
        assert!(matches!(policy.domain, ToolDomain::Workspace));

        let server = KoruMcp::new(Arc::new(Fake), RequestContext::local());
        let tool = server
            .tool_router
            .list_all()
            .into_iter()
            .find(|tool| tool.name == "ensure_file_note")
            .expect("ensure_file_note tool");
        let annotations = tool.annotations.clone().unwrap_or_default();
        assert_eq!(annotations.read_only_hint, Some(false));
        assert_eq!(annotations.destructive_hint, Some(false));
        assert_eq!(annotations.idempotent_hint, Some(true));
        assert_eq!(annotations.open_world_hint, Some(false));

        let input = serde_json::to_value(&tool.input_schema).expect("input schema JSON");
        for field in ["workspace_id", "file_id"] {
            assert!(
                schema_contains_required_field(&input, field),
                "input must require {field}"
            );
        }
        let description = tool.description.as_deref().expect("a description");
        assert!(
            description.contains("created says which happened"),
            "{description}"
        );
    }

    /// A note is an ordinary document: `read_document` opens it. A file is
    /// still refused, with the get_file guidance intact.
    #[test]
    fn read_document_opens_a_note_and_still_refuses_a_file() {
        let store = MemoryStore::new();
        let file = store.add_file("diagram.png", "image/png");
        let backend = store.backend();
        let context = RequestContext::local();
        let workspace_id = store.workspace.to_storage();

        let note = backend
            .invoke(
                &context,
                "ensure_file_note",
                json!({"workspace_id": workspace_id, "file_id": file.to_storage()}),
            )
            .unwrap();
        let note_id = note["note_id"].as_str().unwrap();
        // What every opener does before the note is read: the store registers
        // it empty, the first opener plants the root (ADR-80).
        store.seed_document_root(StoreDocumentId::parse(note_id).unwrap(), "diagram.png");

        let read = backend
            .invoke(
                &context,
                "read_document",
                json!({"workspace_id": workspace_id, "document_id": note_id}),
            )
            .unwrap();
        assert_eq!(read["document_id"], note_id);
        assert!(read["root_node_id"].is_string());

        let refused = backend
            .invoke(
                &context,
                "read_document",
                json!({"workspace_id": workspace_id, "document_id": file.to_storage()}),
            )
            .unwrap_err();
        assert_eq!(refused.code, "invalid_request");
        assert!(refused.message.contains("get_file"), "{refused}");
    }

    #[test]
    fn trashed_and_missing_documents_and_files_return_resource_errors() {
        let store = MemoryStore::new();
        let page = store.add_page("Trashed page");
        let file = store.add_file("trashed.png", "image/png");
        let live_page = store.add_page("Live page");
        {
            let mut entries = store.entries.lock().unwrap();
            for entry in entries.iter_mut() {
                if entry.id == page || entry.id == file {
                    entry.trashed_at = Some(koru_store_core::model::Timestamp::from_millis(42));
                }
            }
        }
        let backend = store.backend();
        let context = RequestContext::local();
        let workspace_id = store.workspace.to_storage();
        let missing_id = StoreDocumentId::new().to_storage();

        let trashed_doc = backend
            .invoke(
                &context,
                "read_document",
                json!({"workspace_id": workspace_id, "document_id": page.to_storage()}),
            )
            .unwrap_err();
        assert_eq!(trashed_doc.code, "in_trash", "{trashed_doc}");
        assert!(trashed_doc.message.contains("Trash"), "{trashed_doc}");

        let missing_doc = backend
            .invoke(
                &context,
                "read_document",
                json!({"workspace_id": workspace_id, "document_id": missing_id}),
            )
            .unwrap_err();
        assert_eq!(missing_doc.code, "not_found", "{missing_doc}");

        for tool in ["get_file", "read_file"] {
            let trashed_file = backend
                .invoke(
                    &context,
                    tool,
                    json!({"workspace_id": workspace_id, "file_id": file.to_storage()}),
                )
                .unwrap_err();
            assert_eq!(trashed_file.code, "in_trash", "{tool}: {trashed_file}");

            let missing_file = backend
                .invoke(
                    &context,
                    tool,
                    json!({"workspace_id": workspace_id, "file_id": missing_id}),
                )
                .unwrap_err();
            assert_eq!(missing_file.code, "not_found", "{tool}: {missing_file}");

            let wrong_kind = backend
                .invoke(
                    &context,
                    tool,
                    json!({"workspace_id": workspace_id, "file_id": live_page.to_storage()}),
                )
                .unwrap_err();
            assert_eq!(wrong_kind.code, "invalid_request", "{tool}: {wrong_kind}");
        }
    }

    /// Search admits note hits beside page hits; file hits stay out, and a
    /// workspace-level hit (no document) stays out with them.
    #[test]
    fn search_documents_returns_note_hits() {
        let store = MemoryStore::new();
        store.add_file("diagram.png", "image/png");
        {
            let mut hits = store.search_hits.lock().unwrap();
            hits.push(a_search_hit(koru_core::explore::KIND_DOCUMENT));
            hits.push(a_search_hit(koru_core::explore::KIND_NOTE));
            hits.push(a_search_hit(koru_core::explore::KIND_FILE));
            // A folder is named by `list_documents`; it has no nodes to find.
            hits.push(a_search_hit(koru_core::explore::KIND_FOLDER));
            let mut workspace_hit = a_search_hit("");
            workspace_hit.document = None;
            hits.push(workspace_hit);
        }
        let backend = store.backend();

        let found = backend
            .invoke(
                &RequestContext::local(),
                "search_documents",
                json!({"query": "remembered"}),
            )
            .unwrap();
        let kinds: Vec<&str> = found["hits"]
            .as_array()
            .unwrap()
            .iter()
            .map(|hit| hit["document_kind"].as_str().unwrap())
            .collect();
        assert_eq!(
            kinds,
            vec![
                koru_core::explore::KIND_DOCUMENT,
                koru_core::explore::KIND_NOTE
            ]
        );
    }

    /// An agent no longer invents a UUID for each block: through the real
    /// create and edit paths, ids left out and local names come back minted
    /// in `created`, name the nodes the read shows, and a replayed create
    /// answers the ids the first call stored.
    #[test]
    fn the_server_mints_new_node_ids_and_answers_which() {
        let store = MemoryStore::new();
        let backend = store.backend();
        let context = RequestContext::local();
        let workspace_id = store.workspace.to_storage();
        let parent_of = |read: &Value, id: &Value| {
            read["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .find(|node| node["node_id"] == *id)
                .unwrap_or_else(|| panic!("{id} is a node of {read}"))["parent_id"]
                .clone()
        };

        let request = json!({
            "workspace_id": workspace_id,
            "title": "Jokes",
            "idempotency_key": "dddddddd-dddd-4ddd-8ddd-dddddddddddd",
            "initial_operations": [
                {"op": "insert", "node_id": "q", "parent_id": "root", "kind": "paragraph",
                 "text": "Why?"},
                {"op": "insert", "parent_id": "root", "after_node_id": "q", "kind": "paragraph",
                 "text": "Because."},
                {"op": "set_mark", "node_id": "q", "expected": "Why?", "start_utf8": 0,
                 "end_utf8": 3, "mark": "bold", "on": true},
            ],
        });
        let made = backend
            .invoke(&context, "create_document", request.clone())
            .unwrap();
        let created = &made["created"];
        assert_eq!(created["root"], made["root_node_id"]);
        assert_eq!(parent_of(&made, &created["q"]), made["root_node_id"]);
        assert_eq!(parent_of(&made, &created["1"]), made["root_node_id"]);
        let texts: Vec<&Value> = made["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|node| &node["content"]["text"])
            .collect();
        assert_eq!(texts[1..], [&json!("Why?"), &json!("Because.")]);

        // A retry with the same key replays the first document, and the ids
        // it answers are the ones that document holds, not new ones.
        let again = backend
            .invoke(&context, "create_document", request)
            .unwrap();
        assert_eq!(again["document_id"], made["document_id"]);
        assert_eq!(again["created"], made["created"]);

        // An edit mixes a caller's UUID, an omitted id and local names.
        let document_id = made["document_id"].as_str().unwrap();
        let mine = "eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee";
        let edited = backend
            .invoke(
                &context,
                "edit_document",
                json!({
                    "workspace_id": workspace_id,
                    "document_id": document_id,
                    "base_revision": made["revision"],
                    "operations": [
                        {"op": "insert", "node_id": "box", "parent_id": made["root_node_id"],
                         "after_node_id": created["1"], "kind": "callout", "text": ""},
                        {"op": "insert", "node_id": mine, "parent_id": "box",
                         "kind": "paragraph", "text": "Mine"},
                        {"op": "insert", "parent_id": "box", "after_node_id": mine,
                         "kind": "paragraph", "text": "Minted"},
                    ],
                }),
            )
            .unwrap();
        let minted = &edited["created"];
        assert_eq!(
            minted.as_object().unwrap().len(),
            2,
            "a caller's UUID is not reported: {minted}"
        );
        let read = backend
            .invoke(
                &context,
                "read_document",
                json!({"workspace_id": workspace_id, "document_id": document_id}),
            )
            .unwrap();
        assert_eq!(parent_of(&read, &json!(mine)), minted["box"]);
        assert_eq!(parent_of(&read, &minted["2"]), minted["box"]);

        // Nothing is written when a name cannot be resolved.
        let refused = backend
            .invoke(
                &context,
                "edit_document",
                json!({
                    "workspace_id": workspace_id,
                    "document_id": document_id,
                    "base_revision": edited["revision"],
                    "operations": [
                        {"op": "insert", "parent_id": "nowhere", "kind": "paragraph", "text": "x"},
                    ],
                }),
            )
            .unwrap_err();
        assert_eq!(refused.code, "invalid_request");
        assert!(refused.message.contains("nowhere"), "{refused}");
    }

    /// `edit_document` admits every kind `read_document` reads, so a note takes
    /// the same durable edit a page does — persisted through the embedded port
    /// and visible to the next read.
    #[test]
    fn edit_document_writes_to_a_note() {
        let store = MemoryStore::new();
        let file = store.add_file("diagram.png", "image/png");
        let backend = store.backend();
        let context = RequestContext::local();
        let workspace_id = store.workspace.to_storage();

        let note = backend
            .invoke(
                &context,
                "ensure_file_note",
                json!({"workspace_id": workspace_id, "file_id": file.to_storage()}),
            )
            .unwrap();
        let note_id = note["note_id"].as_str().unwrap();
        store.seed_document_root(StoreDocumentId::parse(note_id).unwrap(), "diagram.png");

        let read = backend
            .invoke(
                &context,
                "read_document",
                json!({"workspace_id": workspace_id, "document_id": note_id}),
            )
            .unwrap();
        let paragraph = read["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|node| node["kind"] == "paragraph")
            .unwrap()["node_id"]
            .as_str()
            .unwrap()
            .to_owned();

        backend
            .invoke(
                &context,
                "edit_document",
                json!({
                    "workspace_id": workspace_id,
                    "document_id": note_id,
                    "base_revision": read["revision"],
                    "operations": [{
                        "op": "replace_text",
                        "node_id": paragraph,
                        "expected": "",
                        "text": "Taken with the wide lens",
                    }]
                }),
            )
            .unwrap();

        let reread = backend
            .invoke(
                &context,
                "read_document",
                json!({"workspace_id": workspace_id, "document_id": note_id}),
            )
            .unwrap();
        assert!(
            reread["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|node| node["content"]["text"] == "Taken with the wide lens"),
            "the edit did not persist: {reread}"
        );
    }

    // ------------------------------------------ a move changes placement only
    //
    // Root-catalog Plan 3.3: a Workspace moved between Profiles keeps its
    // UUID, replica, incarnation and every document (Plan 1.2), so hosted
    // creation that overlaps a move writes the same histories and blobs it
    // would have written without one. The session half — a Profile grant
    // losing the Workspace, a UUID grant keeping it — rides on the same
    // in-memory composition.

    /// The hosted claim check, allowing: these tests are about moves, not
    /// claims.
    struct AllowClaims;

    impl DocumentClaims for AllowClaims {
        fn enforce(&self, _: &str, _: &str, _: &[String]) -> Result<(), ToolError> {
            Ok(())
        }
    }

    /// A UUID-granted connection's resolver. The set never changes; the
    /// placement revision moves each time a device moves the Workspace.
    struct Pinned {
        workspace: StoreWorkspaceId,
        placement_revision: std::sync::atomic::AtomicU64,
    }

    impl Pinned {
        fn moved(&self) {
            self.placement_revision
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }

    impl AccessResolver for Pinned {
        fn resolve(&self, _: Option<&AccessRevision>) -> AccessResolution {
            AccessResolution::Resolved(ResolvedAccess {
                access: WorkspaceAccess::selected([self.workspace]),
                pending: Vec::new(),
                revision: AccessRevision {
                    placement_revision: self
                        .placement_revision
                        .load(std::sync::atomic::Ordering::SeqCst),
                    membership_epoch: 1,
                    authorization_version: 1,
                },
            })
        }
    }

    /// A Profile-granted connection's resolver: it holds the Workspace
    /// while the Workspace is placed under its Profile and not after.
    struct Following {
        workspace: StoreWorkspaceId,
        placed_under_grant: std::sync::atomic::AtomicBool,
    }

    impl AccessResolver for Following {
        fn resolve(&self, _: Option<&AccessRevision>) -> AccessResolution {
            let placed = self
                .placed_under_grant
                .load(std::sync::atomic::Ordering::SeqCst);
            AccessResolution::Resolved(ResolvedAccess {
                access: WorkspaceAccess::selected(placed.then_some(self.workspace)),
                pending: Vec::new(),
                revision: AccessRevision::default(),
            })
        }
    }

    /// The blob store behind the upload route: the content address of the
    /// bytes, as the real stores answer it.
    struct HashingBlobStore;

    impl ImageBlobStore for HashingBlobStore {
        fn put_image(
            &self,
            _: &str,
            bytes: Vec<u8>,
            mime: &str,
            filename: Option<&str>,
        ) -> Result<Blob, ToolError> {
            Ok(Blob {
                hash: koru_store_core::model::BlobHash::from_digest(
                    "b3",
                    &koru_store_core::lifecycle::checksum(&bytes),
                )
                .unwrap(),
                size: bytes.len() as u64,
                mime: mime.into(),
                filename: filename.map(str::to_owned),
                created_at: koru_store_core::model::Timestamp::from_millis(0),
                attributes: Default::default(),
            })
        }
    }

    fn hosted_context(
        workspace: StoreWorkspaceId,
        principal: &str,
        resolver: Arc<dyn AccessResolver>,
    ) -> RequestContext {
        RequestContext::selected(
            "us",
            principal,
            [Scope::ReadDocuments, Scope::EditDocuments],
            [workspace],
        )
        .with_capabilities(HostCapabilities::rung1())
        .with_document_claims(Arc::new(AllowClaims))
        .with_access_resolver(AccessRevision::default(), resolver)
    }

    /// **Concurrent creation and moves keep the same histories and blobs**
    /// (ROADMAP Plan 3.3 verification; the in-repo half of the M3 incident).
    /// A UUID-granted hosted session creates a document, the Workspace is
    /// moved to another Profile, an image upload minted before the move is
    /// completed and placed after it, the Workspace moves again: the
    /// document id, the creation's history and the blob hash are the ones
    /// the calls answered, the move wrote nothing into the document, and the
    /// final document contains the creation's history whole. A
    /// Profile-granted session on the same composition loses the Workspace
    /// with the move while the pinned one continues.
    #[test]
    fn hosted_creation_and_image_upload_continue_unchanged_while_the_workspace_moves() {
        let store = MemoryStore::new();
        let uploads = ImageUploads::new();
        let backend = store
            .backend()
            .with_upload_origin("http://127.0.0.1:1")
            .with_uploads(uploads.clone());
        let executor = WorkspaceToolExecutor::new(Arc::new(backend));
        let pinned = Arc::new(Pinned {
            workspace: store.workspace,
            placement_revision: std::sync::atomic::AtomicU64::new(1),
        });
        let following = Arc::new(Following {
            workspace: store.workspace,
            placed_under_grant: std::sync::atomic::AtomicBool::new(true),
        });
        let by_uuid = hosted_context(store.workspace, "app-connection:pinned", pinned.clone());
        let by_profile =
            hosted_context(store.workspace, "app-connection:profile", following.clone());
        let workspace_id = store.workspace.to_storage();

        // Both sessions reach the Workspace before the move.
        let made = executor
            .invoke(
                &by_uuid,
                "create_document",
                json!({
                    "workspace_id": workspace_id,
                    "title": "Field notes",
                    "initial_operations": [
                        {"op": "insert", "parent_id": "root", "kind": "paragraph",
                         "text": "Before the move"},
                    ],
                }),
            )
            .unwrap();
        let document_id = made["document_id"].as_str().unwrap().to_owned();
        let document = StoreDocumentId::parse(&document_id).unwrap();
        assert!(
            made["idempotency_key"].is_string(),
            "a hosted creation always answers its key: {made}"
        );
        assert!(made.get("history").is_none(), "history is a device's");
        executor
            .invoke(
                &by_profile,
                "read_document",
                json!({ "workspace_id": workspace_id, "document_id": document_id }),
            )
            .unwrap();
        let created_snapshot = store.snapshots.lock().unwrap()[&document].clone();

        // The upload is minted, then a device moves the Workspace out of
        // the Profile the second connection was granted.
        let grant = executor
            .invoke(
                &by_uuid,
                "create_image_upload",
                json!({ "workspace_id": workspace_id, "name": "lens.png" }),
            )
            .unwrap();
        let upload_id = grant["upload_id"].as_str().unwrap().to_owned();
        let token = grant["upload"]["headers"]["authorization"]
            .as_str()
            .unwrap()
            .strip_prefix(image_upload::UPLOAD_AUTHORIZATION_SCHEME)
            .unwrap()
            .trim()
            .to_owned();
        pinned.moved();
        following
            .placed_under_grant
            .store(false, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(
            store.snapshots.lock().unwrap()[&document],
            created_snapshot,
            "a move is a placement change; it writes nothing into a document"
        );

        // The Profile-granted session loses the Workspace on its next call,
        // with no new input and no fallback; the pinned one carries on.
        let lost = executor
            .invoke(
                &by_profile,
                "read_document",
                json!({ "workspace_id": workspace_id, "document_id": document_id }),
            )
            .unwrap_err();
        assert_eq!(lost.code, "permission_denied");
        let listed = executor
            .invoke(&by_profile, "list_workspaces", json!({}))
            .unwrap();
        assert_eq!(listed["workspaces"], json!([]));

        // The upload completes and is placed after the move, and the
        // Workspace moves once more while it is being placed.
        let mut png = Vec::new();
        image::RgbaImage::new(2, 3)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let verified = uploads
            .complete(
                &upload_id,
                &token,
                &png,
                koru_store_core::model::Timestamp::now().millis(),
                &HashingBlobStore,
            )
            .unwrap();
        pinned.moved();
        let placed = executor
            .invoke(
                &by_uuid,
                "add_image",
                json!({
                    "workspace_id": workspace_id,
                    "document_id": document_id,
                    "base_revision": made["revision"],
                    "upload_id": upload_id,
                    "parent_id": made["root_node_id"],
                    "caption": "Lens",
                }),
            )
            .unwrap();
        let expected_hash = format!("b3:{}", koru_store_core::lifecycle::checksum(&png));
        assert_eq!(
            placed["hash"],
            json!(expected_hash),
            "the blob is the bytes' address"
        );
        assert_eq!(verified.hash, expected_hash);
        assert_eq!(placed["width"], 2);
        assert_eq!(placed["height"], 3);

        // The same document, under the moved placement: one id in the list,
        // the creation's history contained whole, the paragraph and the
        // image both present, and the revision the call answered.
        let documents = executor
            .invoke(
                &by_uuid,
                "list_documents",
                json!({ "workspace_id": workspace_id }),
            )
            .unwrap();
        let ids: Vec<&str> = documents["documents"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, vec![document_id.as_str()]);
        let read = executor
            .invoke(
                &by_uuid,
                "read_document",
                json!({ "workspace_id": workspace_id, "document_id": document_id }),
            )
            .unwrap();
        assert_eq!(read["document_id"], made["document_id"]);
        assert_eq!(read["root_node_id"], made["root_node_id"]);
        assert_eq!(
            decoded_revision(read["revision"].as_str().unwrap()).unwrap(),
            decoded_revision(placed["revision"].as_str().unwrap()).unwrap()
        );
        let nodes = read["nodes"].as_array().unwrap();
        assert!(
            nodes
                .iter()
                .any(|node| node["content"]["text"] == "Before the move")
        );
        assert!(
            nodes
                .iter()
                .any(|node| node["content"]["hash"] == json!(expected_hash))
        );
        let before = WorkspaceDoc::from_snapshot(&created_snapshot).unwrap();
        let after =
            WorkspaceDoc::from_snapshot(&store.snapshots.lock().unwrap()[&document]).unwrap();
        assert_eq!(
            before.version(),
            decoded_revision(made["revision"].as_str().unwrap()).unwrap()
        );
        assert!(
            after.doc().oplog_vv().includes_vv(&before.doc().oplog_vv()),
            "the creation's history is a prefix of the document's, not a new lineage"
        );
        assert!(placed.get("history").is_none());
    }

    // A revision is a causal vector, not a canonical byte encoding: Loro's
    // map iteration can encode equal vectors in different entry orders.
    fn decoded_revision(encoded: &str) -> Result<loro::VersionVector, ToolError> {
        let bytes = unhex(encoded)?;
        loro::VersionVector::decode(&bytes)
            .map_err(|error| ToolError::invalid(format!("invalid revision: {error}")))
    }

    #[test]
    fn revision_comparison_decodes_entry_order_and_refuses_invalid_evidence() {
        let first = "029493bab193e8c5c20150c4f9a99c9db5ebf68d0116";
        let reordered = "02c4f9a99c9db5ebf68d01169493bab193e8c5c20150";
        assert_ne!(first, reordered);
        let vector = decoded_revision(first).unwrap();
        assert_eq!(vector, decoded_revision(reordered).unwrap());
        assert_ne!(vector, loro::VersionVector::default());
        assert!(decoded_revision("zz").is_err());
        assert!(decoded_revision("ff").is_err());
    }

    // ------------------------------------------ writes reach only what reads reach
    //
    // Every write and history tool admits the manifest kinds `read_document`
    // opens and refuses the rest before it joins, stamps, captures or creates
    // anything. A run is today's case and a canvas the next (canvas P1.3a).
    // Both are seeded as ordinary node trees, so a tool that forgot to ask
    // would *succeed* here rather than fail for some other reason.

    /// Manifest kinds the read tools refuse. `"canvas"` is spelled out: its
    /// constant lands in `koru_core::explore` with the canvas itself.
    const UNREADABLE: [&str; 2] = [koru_core::explore::KIND_RUN, "canvas"];

    fn call(backend: &LocalBackend, tool: &str, arguments: Value) -> Result<Value, ToolError> {
        backend.invoke(&RequestContext::local(), tool, arguments)
    }

    /// Refused by kind, in `read_document`'s own words, naming `field`.
    #[track_caller]
    fn assert_refused_by_kind(result: Result<Value, ToolError>, field: &str) {
        let error = result.expect_err("a kind the read tools refuse must be refused");
        assert_eq!(error.code, "invalid_request", "{error}");
        assert!(
            error
                .message
                .starts_with(&format!("{field} is not a page or a note")),
            "{error}"
        );
    }

    /// Whether `read_document` shows `text` on some node of `document`.
    fn reads_back(
        backend: &LocalBackend,
        workspace_id: &str,
        document: StoreDocumentId,
        text: &str,
    ) -> bool {
        let read = call(
            backend,
            "read_document",
            json!({"workspace_id": workspace_id, "document_id": document.to_storage()}),
        )
        .unwrap();
        read["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|node| node["content"]["text"] == text)
    }

    /// The rule's other half, pinned beside it: the same kinds stay out of
    /// listing, search and reading, so the gate is the read set rather than a
    /// second list that can drift from it.
    #[test]
    fn the_read_tools_refuse_the_kinds_the_write_tools_refuse() {
        let store = MemoryStore::new();
        let backend = store.backend();
        let workspace_id = store.workspace.to_storage();
        for kind in UNREADABLE {
            let unreadable = store.add_document(kind, "Not a page", "");
            store.search_hits.lock().unwrap().push(a_search_hit(kind));
            assert_refused_by_kind(
                call(
                    &backend,
                    "read_document",
                    json!({"workspace_id": workspace_id, "document_id": unreadable.to_storage()}),
                ),
                "document_id",
            );
        }
        let listed = call(
            &backend,
            "list_documents",
            json!({"workspace_id": workspace_id}),
        )
        .unwrap();
        assert_eq!(listed["documents"], json!([]), "{listed}");
        let found = call(&backend, "search_documents", json!({"query": "remembered"})).unwrap();
        assert_eq!(found["hits"], json!([]), "{found}");
    }

    #[test]
    fn edit_document_writes_only_the_kinds_read_document_reads() {
        let store = MemoryStore::new();
        let backend = store.backend();
        let workspace_id = store.workspace.to_storage();
        let edit = |document: StoreDocumentId| {
            let (revision, line) = store.stored(document);
            call(
                &backend,
                "edit_document",
                json!({
                    "workspace_id": workspace_id,
                    "document_id": document.to_storage(),
                    "base_revision": revision,
                    "operations": [{
                        "op": "replace_text",
                        "node_id": line.to_storage(),
                        "expected": "",
                        "text": "Written through MCP",
                    }]
                }),
            )
        };

        for kind in UNREADABLE {
            let unreadable = store.add_document(kind, "Not a page", "");
            let before = store.state();
            assert_refused_by_kind(edit(unreadable), "document_id");
            // Not even the id stamp an edit's join would have persisted.
            assert!(store.state() == before, "a refused {kind} edit wrote");
        }

        let page = store.add_page("A page");
        edit(page).unwrap();
        assert!(reads_back(
            &backend,
            &workspace_id,
            page,
            "Written through MCP"
        ));
    }

    #[test]
    fn extract_to_document_moves_only_between_kinds_read_document_reads() {
        let store = MemoryStore::new();
        let backend = store.backend();
        let workspace_id = store.workspace.to_storage();
        let page_kind = koru_core::explore::KIND_DOCUMENT;
        // Into `target` when there is one, into a new page otherwise.
        let extract = |source: StoreDocumentId, target: Option<StoreDocumentId>| {
            let (revision, line) = store.stored(source);
            call(
                &backend,
                "extract_to_document",
                json!({
                    "workspace_id": workspace_id,
                    "source_document_id": source.to_storage(),
                    "base_revision": revision,
                    "source_node_id": line.to_storage(),
                    "expected": "Moved across",
                    "target_document_id": target.map(|target| target.to_storage()),
                    "new_document_title": target.is_none().then_some("Never created"),
                }),
            )
        };

        for kind in UNREADABLE {
            let unreadable = store.add_document(kind, "Not a page", "Moved across");
            let page = store.add_document(page_kind, "A page", "Moved across");
            let before = store.state();
            // Out of it, into a page or into a new one — which would otherwise
            // have been created before the source was ever read.
            assert_refused_by_kind(extract(unreadable, Some(page)), "source_document_id");
            assert_refused_by_kind(extract(unreadable, None), "source_document_id");
            // And out of a page into it.
            assert_refused_by_kind(extract(page, Some(unreadable)), "target_document_id");
            assert!(store.state() == before, "a refused {kind} extract wrote");
        }

        let source = store.add_document(page_kind, "Source", "Moved across");
        let destination = store.add_page("Destination");
        let moved = extract(source, Some(destination)).unwrap();
        assert_eq!(moved["document_id"], destination.to_storage());
        assert!(reads_back(
            &backend,
            &workspace_id,
            destination,
            "Moved across"
        ));
        assert!(!reads_back(&backend, &workspace_id, source, "Moved across"));
    }

    #[test]
    fn save_document_version_marks_only_the_kinds_read_document_reads() {
        let store = MemoryStore::new();
        let backend = store.backend();
        let workspace_id = store.workspace.to_storage();
        let save = |document: StoreDocumentId| {
            call(
                &backend,
                "save_document_version",
                json!({
                    "workspace_id": workspace_id,
                    "document_id": document.to_storage(),
                    "label": "Before the rewrite",
                }),
            )
        };

        for kind in UNREADABLE {
            let unreadable = store.add_document(kind, "Not a page", "");
            let before = store.state();
            assert_refused_by_kind(save(unreadable), "document_id");
            assert!(store.state() == before, "a refused {kind} save captured");
        }

        let page = store.add_page("A page");
        let saved = save(page).unwrap();
        assert_eq!(saved["document"], page.to_storage());
        assert_eq!(store.markers.lock().unwrap().len(), 1);
    }

    #[test]
    fn list_document_versions_lists_only_the_kinds_read_document_reads() {
        let store = MemoryStore::new();
        let backend = store.backend();
        let workspace_id = store.workspace.to_storage();
        let list = |document: StoreDocumentId| {
            call(
                &backend,
                "list_document_versions",
                json!({"workspace_id": workspace_id, "document_id": document.to_storage()}),
            )
        };

        for kind in UNREADABLE {
            let unreadable = store.add_document(kind, "Not a page", "");
            // It has a history to list, so only its kind can refuse it.
            store.mark(unreadable);
            assert_refused_by_kind(list(unreadable), "document_id");
        }

        let page = store.add_page("A page");
        let marked = store.mark(page);
        let listed = list(page).unwrap();
        assert_eq!(
            listed["entries"][0]["id"],
            marked.id.to_storage(),
            "{listed}"
        );
        assert_eq!(listed["entries"].as_array().unwrap().len(), 1, "{listed}");
    }

    #[test]
    fn restore_document_version_restores_only_the_kinds_read_document_reads() {
        let store = MemoryStore::new();
        let backend = store.backend();
        let workspace_id = store.workspace.to_storage();
        let restore = |document: StoreDocumentId, entry: &HistoryEntry| {
            let (revision, _) = store.stored(document);
            call(
                &backend,
                "restore_document_version",
                json!({
                    "workspace_id": workspace_id,
                    "document_id": document.to_storage(),
                    "entry_id": entry.id.to_storage(),
                    "base_revision": revision,
                }),
            )
        };

        for kind in UNREADABLE {
            let unreadable = store.add_document(kind, "Not a page", "");
            let entry = store.mark(unreadable);
            let before = store.state();
            assert_refused_by_kind(restore(unreadable, &entry), "document_id");
            assert!(store.state() == before, "a refused {kind} restore wrote");
        }

        // A page restores: marked, rewritten, and back to what was marked.
        let page = store.add_document(koru_core::explore::KIND_DOCUMENT, "A page", "Kept");
        let entry = store.mark(page);
        let (revision, line) = store.stored(page);
        call(
            &backend,
            "edit_document",
            json!({
                "workspace_id": workspace_id,
                "document_id": page.to_storage(),
                "base_revision": revision,
                "operations": [{
                    "op": "replace_text",
                    "node_id": line.to_storage(),
                    "expected": "Kept",
                    "text": "Rewritten",
                }]
            }),
        )
        .unwrap();
        assert!(reads_back(&backend, &workspace_id, page, "Rewritten"));
        restore(page, &entry).unwrap();
        assert!(reads_back(&backend, &workspace_id, page, "Kept"));
    }

    // ------------------------------------------------- update_task, in memory

    /// A page whose one line is a task due 2026-09-04, made the way an agent
    /// makes one: a `koru.due` through `edit_document`.
    fn a_task(store: &Arc<MemoryStore>, text: &str) -> (StoreDocumentId, NodeId) {
        let page = store.add_document(koru_core::explore::KIND_DOCUMENT, "Plan", text);
        let (revision, line) = store.stored(page);
        call(
            &store.backend(),
            "edit_document",
            json!({
                "workspace_id": store.workspace.to_storage(),
                "document_id": page.to_storage(),
                "base_revision": revision,
                "operations": [{
                    "op": "set_attribute", "node_id": line.to_storage(), "expected": text,
                    "key": "koru.due", "value": {"type": "date", "value": "2026-09-04"},
                }],
            }),
        )
        .expect("a due makes the line a task");
        (page, line)
    }

    /// The node as the store now holds it.
    fn stored_task(store: &MemoryStore, page: StoreDocumentId, line: NodeId) -> koru_core::Node {
        WorkspaceDoc::from_snapshot(&store.snapshots.lock().unwrap()[&page])
            .unwrap()
            .read(line)
            .unwrap()
    }

    /// What `tasks` was split out for: a bridge serving `tasks` alone lists
    /// `update_task` beside `list_tasks`, and completes, reopens, re-dates and
    /// re-prioritises a task with it — through the edit path, so the store
    /// holds the lifecycle the app would have written — and answers the task
    /// as it now is, since it cannot read the document.
    #[tokio::test]
    async fn a_tasks_only_bridge_completes_and_reopens_a_task() {
        use rmcp::ServiceExt;

        let store = MemoryStore::new();
        let (page, line) = a_task(&store, "Ship the report");
        let markers = store.markers.lock().unwrap().len();
        let (server_transport, client_transport) = tokio::io::duplex(64 * 1024);
        let server = KoruMcp::new(Arc::new(store.backend()), RequestContext::local())
            .with_toolsets(Toolsets::parse("tasks").expect("tasks"));
        let server_task = tokio::spawn(async move {
            if let Ok(running) = server.serve(server_transport).await {
                let _ = running.waiting().await;
            }
        });
        let client = ().serve(client_transport).await.expect("MCP initialize handshake");

        let listed: HashSet<String> = client
            .peer()
            .list_all_tools()
            .await
            .expect("tools/list")
            .into_iter()
            .map(|tool| tool.name.to_string())
            .collect();
        let expected: HashSet<String> = [
            "get_documentation",
            "list_workspaces",
            "list_tasks",
            "list_task_lists",
            "create_task",
            "update_task",
            "delete_task",
            "create_task_list",
            "update_task_list",
        ]
        .map(String::from)
        .into();
        assert_eq!(listed, expected);

        let update = |changes: Value| {
            let mut arguments = json!({
                "workspace_id": store.workspace.to_storage(),
                "document_id": page.to_storage(),
                "node_id": line.to_storage(),
                "expected": "Ship the report",
            });
            arguments
                .as_object_mut()
                .unwrap()
                .extend(changes.as_object().unwrap().clone());
            rmcp::model::CallToolRequestParams::new("update_task")
                .with_arguments(serde_json::from_value(arguments).expect("arguments object"))
        };

        let completed = client
            .peer()
            .call_tool(update(json!({"done": true})))
            .await
            .expect("update_task on a tasks bridge");
        assert_ne!(completed.is_error, Some(true), "{completed:?}");
        let task = &completed.structured_content.as_ref().expect("an answer")["task"];
        assert_eq!(task["lifecycle"], "completed", "{task}");
        assert_eq!(task["title"], "Ship the report");
        assert_eq!(task["due"], json!({"type": "date", "value": "2026-09-04"}));
        let node = stored_task(&store, page, line);
        assert_eq!(
            koru_core::tasks::TaskFields::of(&node).lifecycle.as_str(),
            "completed"
        );
        assert!(node.meta.done, "the checkbox follows the lifecycle");
        assert_eq!(
            store.markers.lock().unwrap().len(),
            markers + 2,
            "the edit's own mcp_before and mcp_after"
        );

        let reopened = client
            .peer()
            .call_tool(update(
                json!({"done": false, "priority": "high", "due": null}),
            ))
            .await
            .expect("a second update");
        assert_ne!(reopened.is_error, Some(true), "{reopened:?}");
        let task = &reopened.structured_content.as_ref().expect("an answer")["task"];
        assert_eq!(task["lifecycle"], "open", "{task}");
        assert_eq!(task["priority"], "high");
        assert_eq!(task["due"], Value::Null);
        let node = stored_task(&store, page, line);
        assert!(
            koru_core::tasks::is_task(&koru_core::tasks::TaskFields::of(&node)),
            "clearing the due keeps the task"
        );

        client.cancel().await.expect("close MCP client");
        server_task.abort();
    }

    /// A task whose text moved since it was listed, or that was removed, is
    /// refused with `list_tasks` as the retry and nothing written. The title
    /// the read model reports — trimmed — still matches the text it came from.
    #[test]
    fn update_task_refuses_a_stale_task_and_writes_nothing() {
        let store = MemoryStore::new();
        let backend = store.backend();
        let (page, line) = a_task(&store, "Ship the report");
        let update = |expected: &str| {
            call(
                &backend,
                "update_task",
                json!({
                    "workspace_id": store.workspace.to_storage(),
                    "document_id": page.to_storage(),
                    "node_id": line.to_storage(),
                    "expected": expected,
                    "done": true,
                }),
            )
        };
        let edit = |operation: Value| {
            let (revision, _) = store.stored(page);
            call(
                &backend,
                "edit_document",
                json!({
                    "workspace_id": store.workspace.to_storage(),
                    "document_id": page.to_storage(),
                    "base_revision": revision,
                    "operations": [operation],
                }),
            )
            .unwrap();
        };

        // Renamed by somebody else after the agent listed it.
        edit(json!({"op": "replace_text", "node_id": line.to_storage(),
                    "expected": "Ship the report", "text": "Ship the final report "}));
        let before = store.state();
        let stale = update("Ship the report").expect_err("the listed title is stale");
        assert_eq!(stale.code, "precondition_failed", "{stale}");
        assert_eq!(stale.details.as_ref().unwrap()["retry"], "list_tasks");
        assert!(store.state() == before, "a refused update wrote");

        // The title list_tasks reports now is the trimmed text, and matches.
        let done = update("Ship the final report").expect("the current title");
        assert_eq!(done["task"]["lifecycle"], "completed");

        // Removed after it was listed.
        edit(json!({"op": "remove", "node_id": line.to_storage(),
                    "expected": "Ship the final report "}));
        let before = store.state();
        let gone = update("Ship the final report").expect_err("the task is gone");
        assert_eq!(gone.code, "stale_node", "{gone}");
        assert_eq!(gone.details.as_ref().unwrap()["retry"], "list_tasks");
        assert!(store.state() == before, "a refused update wrote");
    }

    /// A node id that names nothing, and a node that is not a task, are
    /// refused rather than made into one; so is a call that asks for no
    /// change, and an unknown field.
    #[test]
    fn update_task_refuses_an_unknown_task() {
        let store = MemoryStore::new();
        let backend = store.backend();
        let page = store.add_document(koru_core::explore::KIND_DOCUMENT, "Plan", "Just a note");
        let (_, line) = store.stored(page);
        let update = |node: NodeId, changes: Value| {
            let mut arguments = json!({
                "workspace_id": store.workspace.to_storage(),
                "document_id": page.to_storage(),
                "node_id": node.to_storage(),
                "expected": "Just a note",
            });
            arguments
                .as_object_mut()
                .unwrap()
                .extend(changes.as_object().unwrap().clone());
            call(&backend, "update_task", arguments)
        };
        let before = store.state();

        let nowhere = update(NodeId::new(), json!({"done": true})).unwrap_err();
        assert_eq!(nowhere.code, "stale_node", "{nowhere}");
        assert_eq!(nowhere.details.as_ref().unwrap()["retry"], "list_tasks");

        let plain = update(
            line,
            json!({"due": {"type": "date", "value": "2026-09-04"}}),
        )
        .expect_err("a plain line is not a task");
        assert_eq!(plain.code, "invalid_request", "{plain}");
        assert!(plain.message.contains("not a task"), "{plain}");
        assert!(
            !koru_core::tasks::is_task(&koru_core::tasks::TaskFields::of(&stored_task(
                &store, page, line
            ))),
            "and it did not become one"
        );

        let idle = update(line, json!({})).unwrap_err();
        assert_eq!(idle.code, "invalid_request", "{idle}");
        let unknown = update(line, json!({"done": true, "bogus_field": "Renamed"})).unwrap_err();
        assert!(unknown.message.contains("unknown field"), "{unknown}");
        assert!(store.state() == before, "a refused update wrote");
    }

    /// Standalone tasks and task lists: create lists with color and name,
    /// rename and recolor them, create tasks directly without user documents,
    /// add tasks to lists, update them (including standalone tasks in the
    /// hidden `task-list` doc), and delete them with stale-title protection.
    #[test]
    fn standalone_tasks_and_task_lists_end_to_end() {
        let store = MemoryStore::new();
        let backend = store.backend();
        let ws = store.workspace.to_storage();

        // Initially there are no lists and no documents at all.
        let empty = call(&backend, "list_task_lists", json!({"workspace_id": ws})).unwrap();
        assert_eq!(empty["lists"], json!([]));

        // Create a task list with name and swatch color.
        let created_list = call(
            &backend,
            "create_task_list",
            json!({"workspace_id": ws, "name": "Sprint 4", "color": "teal"}),
        )
        .expect("create_task_list");
        assert_eq!(created_list["created"], true);
        let list_id = created_list["list"]["list_id"]
            .as_str()
            .expect("list_id")
            .to_owned();
        assert_eq!(created_list["list"]["name"], "Sprint 4");
        assert_eq!(created_list["list"]["color"], "teal");

        // Creating a sibling with the same folded name reuses it idempotently.
        let dup = call(
            &backend,
            "create_task_list",
            json!({"workspace_id": ws, "name": "sprint 4", "color": "red"}),
        )
        .expect("duplicate create_task_list reuses existing");
        assert_eq!(dup["created"], false);
        assert_eq!(dup["list"]["list_id"], list_id);
        assert_eq!(dup["list"]["color"], "teal");

        // Rename and recolor the list.
        let renamed = call(
            &backend,
            "update_task_list",
            json!({"workspace_id": ws, "list_id": list_id, "name": "Launch Sprint", "color": "purple"}),
        )
        .expect("update_task_list");
        assert_eq!(renamed["list"]["name"], "Launch Sprint");
        assert_eq!(renamed["list"]["color"], "purple");

        // Invalid color is refused without mutating.
        let bad_color = call(
            &backend,
            "create_task_list",
            json!({"workspace_id": ws, "name": "Bad", "color": "chartreuse"}),
        )
        .unwrap_err();
        assert_eq!(bad_color.code, "invalid_request");

        // Create a standalone task directly inside the list, with due,
        // priority, color, tags, and today pin — no user page is created.
        let created_task = call(
            &backend,
            "create_task",
            json!({
                "workspace_id": ws,
                "title": "Finalize release notes",
                "due": {"type": "date", "value": "2026-12-15"},
                "priority": "urgent",
                "list": list_id,
                "color": "orange",
                "tags": ["release"],
                "today": true,
            }),
        )
        .expect("create_task");
        let task = &created_task["task"];
        let doc_id = task["document_id"]
            .as_str()
            .expect("document_id")
            .to_owned();
        let node_id = task["node_id"].as_str().expect("node_id").to_owned();
        assert_eq!(task["title"], "Finalize release notes");
        assert_eq!(task["lifecycle"], "open");
        assert_eq!(task["due"], json!({"type": "date", "value": "2026-12-15"}));
        assert_eq!(task["priority"], "urgent");
        assert_eq!(task["list"], list_id);
        assert_eq!(task["color"], "orange");
        assert_eq!(task["today"], true);
        assert_eq!(task["tags"].as_array().unwrap().len(), 1);

        // No user `page` document was created — only hidden `koru-system` and
        // `task-list` entries exist.
        let entries = store.entries.lock().unwrap().clone();
        assert!(
            entries
                .iter()
                .all(|e| e.kind != koru_core::explore::KIND_DOCUMENT),
            "standalone create_task must not create a user page: {entries:?}"
        );
        assert!(
            entries
                .iter()
                .any(|e| e.kind == koru_core::explore::KIND_TASK_LIST)
        );

        // Update the standalone task (rename, complete, unpin today, clear list).
        let updated = call(
            &backend,
            "update_task",
            json!({
                "workspace_id": ws,
                "document_id": doc_id,
                "node_id": node_id,
                "expected": "Finalize release notes",
                "title": "Publish release notes",
                "done": true,
                "today": false,
                "list": null,
            }),
        )
        .expect("update_task on standalone task");
        assert_eq!(updated["task"]["title"], "Publish release notes");
        assert_eq!(updated["task"]["lifecycle"], "completed");
        assert_eq!(updated["task"]["today"], false);
        assert_eq!(updated["task"]["list"], Value::Null);

        // Delete with stale expected title is refused.
        let stale_del = call(
            &backend,
            "delete_task",
            json!({
                "workspace_id": ws,
                "document_id": doc_id,
                "node_id": node_id,
                "expected": "Finalize release notes",
            }),
        )
        .unwrap_err();
        assert_eq!(stale_del.code, "precondition_failed");

        // Delete with current title succeeds and removes the node.
        let deleted = call(
            &backend,
            "delete_task",
            json!({
                "workspace_id": ws,
                "document_id": doc_id,
                "node_id": node_id,
                "expected": "Publish release notes",
            }),
        )
        .expect("delete_task");
        assert_eq!(deleted["deleted"], true);
        assert_eq!(deleted["node_id"], node_id);

        // Deleting again reports stale_node.
        let missing = call(
            &backend,
            "delete_task",
            json!({
                "workspace_id": ws,
                "document_id": doc_id,
                "node_id": node_id,
                "expected": "Publish release notes",
            }),
        )
        .unwrap_err();
        assert_eq!(missing.code, "stale_node");
    }

    #[test]
    fn read_document_accepts_koru_doc_urls_as_document_id() {
        let store = MemoryStore::new();
        let backend = store.backend();
        let page = store.add_document(koru_core::explore::KIND_DOCUMENT, "Roadmap", "Ship it");
        let (_, body) = store.stored(page);

        let url = koru_link::document_link(page.as_uuid(), None);
        let read = call(
            &backend,
            "read_document",
            json!({
                "workspace_id": store.workspace.to_storage(),
                "document_id": url,
            }),
        )
        .expect("koru://doc/<uuid> resolves to the document");
        assert_eq!(read["document_id"], page.to_storage());

        let with_fragment = koru_link::document_link(page.as_uuid(), Some(body.as_uuid()));
        let read_fragment = call(
            &backend,
            "read_document",
            json!({
                "workspace_id": store.workspace.to_storage(),
                "document_id": with_fragment,
            }),
        )
        .expect("koru://doc/<uuid>#<node> resolves to the document");
        assert_eq!(read_fragment["document_id"], page.to_storage());

        let chat_url = koru_link::chat_link(uuid::Uuid::new_v4(), None);
        let refused = call(
            &backend,
            "read_document",
            json!({
                "workspace_id": store.workspace.to_storage(),
                "document_id": chat_url,
            }),
        )
        .expect_err("a chat URL is not a document_id");
        assert_eq!(refused.code, "invalid_request");
    }
}

/// Owner-scoped semantic page operations for embedded native clients.
pub mod native;

#[cfg(test)]
mod content_projection_tests;
#[cfg(test)]
mod koru_folders_tests;
