// SPDX-License-Identifier: MPL-2.0

//! Single registry of Koru MCP tool declarations, groups, caller eligibility,
//! handler families, authorization policies, and host catalog projections.
//!
//! Every consumer — desktop MCP, hosted Cloud MCP, Koru AI chat, and Koru Bots
//! — projects from this one table rather than maintaining competing hand-written
//! lists. Host location (`HostCapabilities::is_device`) stays separate from the
//! local handler subset (`HandlerFamilies`), so narrowing Koru AI or Bots never
//! selects hosted claim or history semantics.

use koru_store_core::ids::WorkspaceId as StoreWorkspaceId;
use koru_store_core::model::Scope;
use serde_json::{Value, json};

use crate::{
    HostCapabilities, ToolError, ToolSafety, Toolset, Toolsets, WorkspaceAccess, WorkspaceTool,
    apps, hosted, mini_apps, workspace_tool_catalog,
};

/// Trusted execution caller kind. Constructed only from authenticated local
/// admission or Bot turn binding, never deserialized from model arguments.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum CallerKind {
    Person,
    Bot,
    GlobalBot,
}

/// Which authenticated caller kind may see or invoke a registered tool.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Callers {
    Both,
    BotOnly,
    GlobalBotOnly,
    PersonOrGlobalBot,
    PersonOnly,
}

impl Callers {
    pub const fn allows(self, caller: CallerKind) -> bool {
        match (self, caller) {
            (Self::Both, _) => true,
            (Self::BotOnly, CallerKind::Bot | CallerKind::GlobalBot) => true,
            (Self::GlobalBotOnly, CallerKind::GlobalBot) => true,
            (Self::PersonOrGlobalBot, CallerKind::Person | CallerKind::GlobalBot) => true,
            (Self::PersonOnly, CallerKind::Person) => true,
            _ => false,
        }
    }
}

/// Which execution subsystem owns a tool's handler.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum HandlerFamily {
    Workspace,
    Chat,
    BotDomain,
    MiniApp,
    View,
    HostedClaim,
    /// Folders on disk a workspace holds, reached through the Agent's gateway
    /// (`external_folders`): the local MCP bridge over its own connection,
    /// Koru chats and Bots in process. A host with no disk leaves it out.
    DiskFolders,
}

impl HandlerFamily {
    const fn bit(self) -> u8 {
        1 << (self as u8)
    }
}

/// Bitset of [`HandlerFamily`] values implemented by a host surface.
///
/// Orthogonal to [`HostCapabilities`]: a local surface such as Koru AI stays
/// `HostCapabilities::All` (`is_device() == true`) while selecting only the
/// handler families it can route (`Workspace | Chat | MiniApp`).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct HandlerFamilies(u8);

impl HandlerFamilies {
    pub const WORKSPACE: Self = Self(HandlerFamily::Workspace.bit());
    pub const CHAT: Self = Self(HandlerFamily::Chat.bit());
    pub const BOT_DOMAIN: Self = Self(HandlerFamily::BotDomain.bit());
    pub const MINI_APP: Self = Self(HandlerFamily::MiniApp.bit());
    pub const VIEW: Self = Self(HandlerFamily::View.bit());
    pub const HOSTED_CLAIM: Self = Self(HandlerFamily::HostedClaim.bit());
    pub const DISK_FOLDERS: Self = Self(HandlerFamily::DiskFolders.bit());

    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub const fn contains(self, family: HandlerFamily) -> bool {
        (self.0 & family.bit()) != 0
    }

    /// Local desktop MCP before M3 Bot service adapters are enabled.
    pub const fn local_mcp_m2() -> Self {
        Self::WORKSPACE
            .union(Self::CHAT)
            .union(Self::MINI_APP)
            .union(Self::VIEW)
            .union(Self::DISK_FOLDERS)
    }

    /// Local desktop MCP with M3 Bot service adapters enabled.
    pub const fn local_mcp_with_bots() -> Self {
        Self::local_mcp_m2().union(Self::BOT_DOMAIN)
    }

    /// Koru AI chat dispatcher: routes Workspace, Chat, and MiniApp handlers.
    /// Excludes BotDomain, View, and HostedClaim so Koru AI never advertises
    /// unroutable tools.
    pub const fn koru_ai() -> Self {
        Self::WORKSPACE.union(Self::CHAT).union(Self::MINI_APP)
    }

    /// Koru AI Store adapter alone (workspace tools without chat or mini apps).
    pub const fn koru_ai_store() -> Self {
        Self::WORKSPACE
    }

    /// Hosted Cloud MCP surface.
    pub const fn hosted() -> Self {
        Self::WORKSPACE.union(Self::HOSTED_CLAIM).union(Self::VIEW)
    }

    /// Native Bot workspace/chat/engine surface, and the folders on disk of
    /// the workspace a Bot works in: a native Bot runs in the gateway that
    /// holds them.
    pub const fn bot_native() -> Self {
        Self::WORKSPACE
            .union(Self::CHAT)
            .union(Self::BOT_DOMAIN)
            .union(Self::DISK_FOLDERS)
    }
}

/// How an executor-dispatched tool names or narrows workspaces.
#[derive(Copy, Clone, Debug)]
pub(crate) enum WorkspaceTarget {
    None,
    List,
    One,
    /// **The empty answer travels with the target**, as the function that builds
    /// one. When the intersection is empty the executor answers without calling
    /// the backend at all, and that answer has to be *this tool's* shape.
    Scoped(fn() -> Value),
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum ToolDomain {
    Workspace,
    Chat,
}

#[derive(Copy, Clone, Debug)]
pub(crate) struct ToolPolicy {
    pub scope: Option<Scope>,
    pub workspace: WorkspaceTarget,
    pub domain: ToolDomain,
}

/// One canonical tool registration.
#[derive(Copy, Clone, Debug)]
pub struct ToolSpec {
    pub name: &'static str,
    pub group: Toolset,
    pub callers: Callers,
    pub family: HandlerFamily,
    pub(crate) policy: Option<ToolPolicy>,
    pub safety: ToolSafety,
    /// Whether the Bot host implements this tool in the current delivery.
    /// Workspace tools awaiting Rung 4 retain `Callers::Both` while keeping
    /// `bot_supported: false` so Bots neither list nor execute them.
    pub bot_supported: bool,
}

/// Eligibility inputs for one host/caller/toolset projection.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct CatalogSelection {
    pub caller: CallerKind,
    pub capabilities: HostCapabilities,
    pub families: HandlerFamilies,
    pub toolsets: Toolsets,
}

impl CatalogSelection {
    pub const fn local_mcp(toolsets: Toolsets, families: HandlerFamilies) -> Self {
        Self {
            caller: CallerKind::Person,
            capabilities: HostCapabilities::All,
            families,
            toolsets,
        }
    }

    pub const fn koru_ai() -> Self {
        Self {
            caller: CallerKind::Person,
            capabilities: HostCapabilities::All,
            families: HandlerFamilies::koru_ai(),
            toolsets: Toolsets::all(),
        }
    }

    pub const fn koru_ai_store() -> Self {
        Self {
            caller: CallerKind::Person,
            capabilities: HostCapabilities::All,
            families: HandlerFamilies::koru_ai_store(),
            toolsets: Toolsets::all(),
        }
    }

    /// The same selection on a host that holds folders on disk: the folder
    /// tools join it. A Koru AI host with no disk keeps the selection it had
    /// and lists nothing it cannot answer.
    pub const fn with_disk_folders(mut self) -> Self {
        self.families = self.families.union(HandlerFamilies::DISK_FOLDERS);
        self
    }

    pub const fn hosted(capabilities: HostCapabilities) -> Self {
        Self {
            caller: CallerKind::Person,
            capabilities,
            families: HandlerFamilies::hosted(),
            toolsets: Toolsets::all(),
        }
    }

    pub const fn global_bot_native() -> Self {
        Self {
            caller: CallerKind::GlobalBot,
            toolsets: Toolsets::all(),
            ..Self::bot_native()
        }
    }

    pub const fn bot_native() -> Self {
        Self {
            caller: CallerKind::Bot,
            capabilities: HostCapabilities::All,
            families: HandlerFamilies::bot_native(),
            toolsets: Toolsets::bot_defaults(),
        }
    }
}

const READ_SAFETY: ToolSafety = ToolSafety {
    read_only: true,
    destructive: false,
    idempotent: true,
    open_world: false,
};

const CREATE_NON_IDEMPOTENT: ToolSafety = ToolSafety {
    read_only: false,
    destructive: false,
    idempotent: false,
    open_world: false,
};

const WRITE_IDEMPOTENT: ToolSafety = ToolSafety {
    read_only: false,
    destructive: false,
    idempotent: true,
    open_world: false,
};

const DESTRUCTIVE_IDEMPOTENT: ToolSafety = ToolSafety {
    read_only: false,
    destructive: true,
    idempotent: true,
    open_world: false,
};

const DESTRUCTIVE_NON_IDEMPOTENT: ToolSafety = ToolSafety {
    read_only: false,
    destructive: true,
    idempotent: false,
    open_world: false,
};

const READ_ONE: Option<ToolPolicy> = Some(ToolPolicy {
    scope: Some(Scope::ReadDocuments),
    workspace: WorkspaceTarget::One,
    domain: ToolDomain::Workspace,
});

const EDIT_ONE: Option<ToolPolicy> = Some(ToolPolicy {
    scope: Some(Scope::EditDocuments),
    workspace: WorkspaceTarget::One,
    domain: ToolDomain::Workspace,
});

const CHAT_READ: Option<ToolPolicy> = Some(ToolPolicy {
    scope: None,
    workspace: WorkspaceTarget::None,
    domain: ToolDomain::Chat,
});

/// Every registered tool in Koru, registered once with its group, caller
/// eligibility, handler family, authorization policy, and safety hints.
pub const REGISTRY: &[ToolSpec] = &[
    // ── core ────────────────────────────────────────────────────────────────
    ToolSpec {
        name: "get_documentation",
        group: Toolset::Core,
        callers: Callers::Both,
        family: HandlerFamily::Workspace,
        policy: Some(ToolPolicy {
            scope: None,
            workspace: WorkspaceTarget::None,
            domain: ToolDomain::Workspace,
        }),
        safety: READ_SAFETY,
        bot_supported: true,
    },
    ToolSpec {
        name: "list_workspaces",
        group: Toolset::Core,
        callers: Callers::Both,
        family: HandlerFamily::Workspace,
        policy: Some(ToolPolicy {
            scope: Some(Scope::ReadDocuments),
            workspace: WorkspaceTarget::List,
            domain: ToolDomain::Workspace,
        }),
        safety: READ_SAFETY,
        bot_supported: true,
    },
    // ── docs ────────────────────────────────────────────────────────────────
    ToolSpec {
        name: "list_documents",
        group: Toolset::Docs,
        callers: Callers::Both,
        family: HandlerFamily::Workspace,
        policy: READ_ONE,
        safety: READ_SAFETY,
        bot_supported: true,
    },
    ToolSpec {
        name: "search_documents",
        group: Toolset::Docs,
        callers: Callers::Both,
        family: HandlerFamily::Workspace,
        policy: Some(ToolPolicy {
            scope: Some(Scope::ReadDocuments),
            workspace: WorkspaceTarget::Scoped(empty_search_result),
            domain: ToolDomain::Workspace,
        }),
        safety: READ_SAFETY,
        bot_supported: true,
    },
    ToolSpec {
        name: "read_document",
        group: Toolset::Docs,
        callers: Callers::Both,
        family: HandlerFamily::Workspace,
        policy: READ_ONE,
        safety: READ_SAFETY,
        bot_supported: true,
    },
    ToolSpec {
        name: "create_document",
        group: Toolset::Docs,
        callers: Callers::Both,
        family: HandlerFamily::Workspace,
        policy: EDIT_ONE,
        safety: CREATE_NON_IDEMPOTENT,
        bot_supported: true,
    },
    ToolSpec {
        name: "edit_document",
        group: Toolset::Docs,
        callers: Callers::Both,
        family: HandlerFamily::Workspace,
        policy: EDIT_ONE,
        safety: DESTRUCTIVE_IDEMPOTENT,
        bot_supported: true,
    },
    ToolSpec {
        name: "create_image_upload",
        group: Toolset::Docs,
        callers: Callers::PersonOrGlobalBot,
        family: HandlerFamily::Workspace,
        policy: EDIT_ONE,
        safety: CREATE_NON_IDEMPOTENT,
        bot_supported: true,
    },
    ToolSpec {
        name: "add_image",
        group: Toolset::Docs,
        callers: Callers::PersonOrGlobalBot,
        family: HandlerFamily::Workspace,
        policy: EDIT_ONE,
        safety: CREATE_NON_IDEMPOTENT,
        bot_supported: true,
    },
    ToolSpec {
        name: "replace_image",
        group: Toolset::Docs,
        callers: Callers::PersonOrGlobalBot,
        family: HandlerFamily::Workspace,
        policy: EDIT_ONE,
        safety: DESTRUCTIVE_NON_IDEMPOTENT,
        bot_supported: true,
    },
    ToolSpec {
        name: "extract_to_document",
        group: Toolset::Docs,
        callers: Callers::Both,
        family: HandlerFamily::Workspace,
        policy: EDIT_ONE,
        safety: DESTRUCTIVE_NON_IDEMPOTENT,
        bot_supported: false,
    },
    // View tools (Person-only; follow `docs` group visibility)
    ToolSpec {
        name: apps::SHOW_DOCUMENT,
        group: Toolset::Docs,
        callers: Callers::PersonOnly,
        family: HandlerFamily::View,
        policy: None,
        safety: READ_SAFETY,
        bot_supported: false,
    },
    ToolSpec {
        name: apps::READ_IMAGE,
        group: Toolset::Docs,
        callers: Callers::PersonOnly,
        family: HandlerFamily::View,
        policy: READ_ONE,
        safety: READ_SAFETY,
        bot_supported: false,
    },
    ToolSpec {
        name: apps::WATCH_DOCUMENT,
        group: Toolset::Docs,
        callers: Callers::PersonOnly,
        family: HandlerFamily::View,
        policy: READ_ONE,
        safety: READ_SAFETY,
        bot_supported: false,
    },
    // Hosted claims (Person-only, hosted claim capability only)
    ToolSpec {
        name: hosted::CLAIM_DOCUMENT,
        group: Toolset::Docs,
        callers: Callers::PersonOnly,
        family: HandlerFamily::HostedClaim,
        policy: EDIT_ONE,
        safety: CREATE_NON_IDEMPOTENT,
        bot_supported: false,
    },
    ToolSpec {
        name: hosted::RELEASE_DOCUMENT,
        group: Toolset::Docs,
        callers: Callers::PersonOnly,
        family: HandlerFamily::HostedClaim,
        policy: Some(ToolPolicy {
            scope: Some(Scope::EditDocuments),
            workspace: WorkspaceTarget::None,
            domain: ToolDomain::Workspace,
        }),
        safety: WRITE_IDEMPOTENT,
        bot_supported: false,
    },
    // ── files ───────────────────────────────────────────────────────────────
    ToolSpec {
        name: "list_files",
        group: Toolset::Files,
        callers: Callers::Both,
        family: HandlerFamily::Workspace,
        policy: READ_ONE,
        safety: READ_SAFETY,
        bot_supported: true,
    },
    ToolSpec {
        name: "search_files",
        group: Toolset::Files,
        callers: Callers::Both,
        family: HandlerFamily::Workspace,
        policy: READ_ONE,
        safety: READ_SAFETY,
        bot_supported: true,
    },
    ToolSpec {
        name: "get_file",
        group: Toolset::Files,
        callers: Callers::Both,
        family: HandlerFamily::Workspace,
        policy: READ_ONE,
        safety: READ_SAFETY,
        bot_supported: true,
    },
    ToolSpec {
        name: "read_file",
        group: Toolset::Files,
        callers: Callers::Both,
        family: HandlerFamily::Workspace,
        policy: READ_ONE,
        safety: READ_SAFETY,
        bot_supported: true,
    },
    ToolSpec {
        name: "ensure_file_note",
        group: Toolset::Files,
        callers: Callers::PersonOrGlobalBot,
        family: HandlerFamily::Workspace,
        policy: EDIT_ONE,
        safety: WRITE_IDEMPOTENT,
        bot_supported: true,
    },
    // ── folders on disk ─────────────────────────────────────────────────────
    // Reached through the Agent's gateway. Their own family keeps them out
    // of a host with no disk (hosted MCP, a Koru AI host that holds no
    // folders); the bridge, Koru chats and Bots on the desktop select it.
    ToolSpec {
        name: crate::external_folders::LIST_FOLDERS,
        group: Toolset::Folders,
        callers: Callers::Both,
        family: HandlerFamily::DiskFolders,
        policy: READ_ONE,
        safety: READ_SAFETY,
        bot_supported: true,
    },
    ToolSpec {
        name: crate::external_folders::LIST_ENTRIES,
        group: Toolset::Folders,
        callers: Callers::Both,
        family: HandlerFamily::DiskFolders,
        policy: READ_ONE,
        safety: READ_SAFETY,
        bot_supported: true,
    },
    ToolSpec {
        name: crate::external_folders::SEARCH,
        group: Toolset::Folders,
        callers: Callers::Both,
        family: HandlerFamily::DiskFolders,
        policy: READ_ONE,
        safety: READ_SAFETY,
        bot_supported: true,
    },
    ToolSpec {
        name: crate::external_folders::READ,
        group: Toolset::Folders,
        callers: Callers::Both,
        family: HandlerFamily::DiskFolders,
        policy: READ_ONE,
        safety: READ_SAFETY,
        bot_supported: true,
    },
    // The four that change something on disk. A caller needs the edit scope
    // and the workspace to ask; whether the folder takes the change is its
    // owner's setting, which the gateway checks.
    ToolSpec {
        name: crate::external_folders::WRITE,
        group: Toolset::Folders,
        callers: Callers::Both,
        family: HandlerFamily::DiskFolders,
        policy: EDIT_ONE,
        safety: DESTRUCTIVE_NON_IDEMPOTENT,
        bot_supported: true,
    },
    ToolSpec {
        name: crate::external_folders::CREATE_FOLDER,
        group: Toolset::Folders,
        callers: Callers::Both,
        family: HandlerFamily::DiskFolders,
        policy: EDIT_ONE,
        safety: CREATE_NON_IDEMPOTENT,
        bot_supported: true,
    },
    ToolSpec {
        name: crate::external_folders::RENAME,
        group: Toolset::Folders,
        callers: Callers::Both,
        family: HandlerFamily::DiskFolders,
        policy: EDIT_ONE,
        safety: CREATE_NON_IDEMPOTENT,
        bot_supported: true,
    },
    ToolSpec {
        name: crate::external_folders::RECYCLE,
        group: Toolset::Folders,
        callers: Callers::Both,
        family: HandlerFamily::DiskFolders,
        policy: EDIT_ONE,
        safety: DESTRUCTIVE_NON_IDEMPOTENT,
        bot_supported: true,
    },
    // ── versions ────────────────────────────────────────────────────────────
    ToolSpec {
        name: "save_document_version",
        group: Toolset::Versions,
        callers: Callers::PersonOrGlobalBot,
        family: HandlerFamily::Workspace,
        policy: EDIT_ONE,
        safety: CREATE_NON_IDEMPOTENT,
        bot_supported: true,
    },
    ToolSpec {
        name: "list_document_versions",
        group: Toolset::Versions,
        callers: Callers::PersonOrGlobalBot,
        family: HandlerFamily::Workspace,
        policy: READ_ONE,
        safety: READ_SAFETY,
        bot_supported: true,
    },
    ToolSpec {
        name: "compare_document_versions",
        group: Toolset::Versions,
        callers: Callers::PersonOrGlobalBot,
        family: HandlerFamily::Workspace,
        policy: READ_ONE,
        safety: READ_SAFETY,
        bot_supported: true,
    },
    ToolSpec {
        name: "restore_document_version",
        group: Toolset::Versions,
        callers: Callers::PersonOrGlobalBot,
        family: HandlerFamily::Workspace,
        policy: EDIT_ONE,
        safety: DESTRUCTIVE_IDEMPOTENT,
        bot_supported: true,
    },
    // ── tasks ───────────────────────────────────────────────────────────────
    ToolSpec {
        name: "list_tasks",
        group: Toolset::Tasks,
        callers: Callers::Both,
        family: HandlerFamily::Workspace,
        policy: Some(ToolPolicy {
            scope: Some(Scope::ReadDocuments),
            workspace: WorkspaceTarget::Scoped(empty_task_page),
            domain: ToolDomain::Workspace,
        }),
        safety: READ_SAFETY,
        bot_supported: true,
    },
    ToolSpec {
        name: "list_task_lists",
        group: Toolset::Tasks,
        callers: Callers::Both,
        family: HandlerFamily::Workspace,
        policy: READ_ONE,
        safety: READ_SAFETY,
        bot_supported: true,
    },
    ToolSpec {
        name: "create_task",
        group: Toolset::Tasks,
        callers: Callers::Both,
        family: HandlerFamily::Workspace,
        policy: EDIT_ONE,
        safety: CREATE_NON_IDEMPOTENT,
        bot_supported: true,
    },
    ToolSpec {
        name: "update_task",
        group: Toolset::Tasks,
        callers: Callers::Both,
        family: HandlerFamily::Workspace,
        policy: EDIT_ONE,
        safety: DESTRUCTIVE_IDEMPOTENT,
        bot_supported: true,
    },
    ToolSpec {
        name: "delete_task",
        group: Toolset::Tasks,
        callers: Callers::Both,
        family: HandlerFamily::Workspace,
        policy: EDIT_ONE,
        safety: DESTRUCTIVE_IDEMPOTENT,
        bot_supported: true,
    },
    ToolSpec {
        name: "create_task_list",
        group: Toolset::Tasks,
        callers: Callers::Both,
        family: HandlerFamily::Workspace,
        policy: EDIT_ONE,
        safety: WRITE_IDEMPOTENT,
        bot_supported: true,
    },
    ToolSpec {
        name: "update_task_list",
        group: Toolset::Tasks,
        callers: Callers::Both,
        family: HandlerFamily::Workspace,
        policy: EDIT_ONE,
        safety: WRITE_IDEMPOTENT,
        bot_supported: true,
    },
    // ── chat ────────────────────────────────────────────────────────────────
    ToolSpec {
        name: "list_chats",
        group: Toolset::Chat,
        callers: Callers::Both,
        family: HandlerFamily::Chat,
        policy: CHAT_READ,
        safety: READ_SAFETY,
        bot_supported: true,
    },
    ToolSpec {
        name: "search_chats",
        group: Toolset::Chat,
        callers: Callers::Both,
        family: HandlerFamily::Chat,
        policy: CHAT_READ,
        safety: READ_SAFETY,
        bot_supported: true,
    },
    ToolSpec {
        name: "read_chat",
        group: Toolset::Chat,
        callers: Callers::Both,
        family: HandlerFamily::Chat,
        policy: CHAT_READ,
        safety: READ_SAFETY,
        bot_supported: true,
    },
    // ── mini-apps ───────────────────────────────────────────────────────────
    ToolSpec {
        name: koru_ai_core::mini_apps::CREATE_TOOL,
        group: Toolset::MiniApps,
        callers: Callers::PersonOnly,
        family: HandlerFamily::MiniApp,
        policy: None,
        safety: READ_SAFETY,
        bot_supported: false,
    },
    ToolSpec {
        name: koru_ai_core::mini_apps::LIST_TOOL,
        group: Toolset::MiniApps,
        callers: Callers::PersonOnly,
        family: HandlerFamily::MiniApp,
        policy: None,
        safety: READ_SAFETY,
        bot_supported: false,
    },
    ToolSpec {
        name: koru_ai_core::mini_apps::UPDATE_TOOL,
        group: Toolset::MiniApps,
        callers: Callers::PersonOnly,
        family: HandlerFamily::MiniApp,
        policy: None,
        safety: READ_SAFETY,
        bot_supported: false,
    },
    // ── routines ────────────────────────────────────────────────────────────
    ToolSpec {
        name: "list_routines",
        group: Toolset::Routines,
        callers: Callers::Both,
        family: HandlerFamily::BotDomain,
        policy: None,
        safety: READ_SAFETY,
        bot_supported: true,
    },
    ToolSpec {
        name: "create_routine",
        group: Toolset::Routines,
        callers: Callers::BotOnly,
        family: HandlerFamily::BotDomain,
        policy: None,
        safety: WRITE_IDEMPOTENT,
        bot_supported: true,
    },
    ToolSpec {
        name: "edit_routine",
        group: Toolset::Routines,
        callers: Callers::BotOnly,
        family: HandlerFamily::BotDomain,
        policy: None,
        safety: WRITE_IDEMPOTENT,
        bot_supported: true,
    },
    ToolSpec {
        name: "delete_routine",
        group: Toolset::Routines,
        callers: Callers::BotOnly,
        family: HandlerFamily::BotDomain,
        policy: None,
        safety: DESTRUCTIVE_IDEMPOTENT,
        bot_supported: true,
    },
    ToolSpec {
        name: "run_routine",
        group: Toolset::Routines,
        callers: Callers::BotOnly,
        family: HandlerFamily::BotDomain,
        policy: None,
        safety: WRITE_IDEMPOTENT,
        bot_supported: true,
    },
    ToolSpec {
        name: "set_routine_attention",
        group: Toolset::Routines,
        callers: Callers::BotOnly,
        family: HandlerFamily::BotDomain,
        policy: None,
        safety: WRITE_IDEMPOTENT,
        bot_supported: true,
    },
    ToolSpec {
        name: "read_routine_result",
        group: Toolset::Routines,
        callers: Callers::BotOnly,
        family: HandlerFamily::BotDomain,
        policy: None,
        safety: READ_SAFETY,
        bot_supported: true,
    },
    ToolSpec {
        name: "show_card",
        group: Toolset::Routines,
        callers: Callers::BotOnly,
        family: HandlerFamily::BotDomain,
        policy: None,
        safety: WRITE_IDEMPOTENT,
        bot_supported: true,
    },
    ToolSpec {
        name: "clear_routine_reviews",
        group: Toolset::Routines,
        callers: Callers::BotOnly,
        family: HandlerFamily::BotDomain,
        policy: None,
        safety: WRITE_IDEMPOTENT,
        bot_supported: true,
    },
    // ── memory ──────────────────────────────────────────────────────────────
    ToolSpec {
        name: "read_bot_memory",
        group: Toolset::Memory,
        callers: Callers::Both,
        family: HandlerFamily::BotDomain,
        policy: None,
        safety: READ_SAFETY,
        // Enabled for Bots in Plan 3.5 via the composite `bots_workspace`
        // engine + live Store read handler landed in Plan 3.3.
        bot_supported: true,
    },
    ToolSpec {
        name: "list_seen",
        group: Toolset::Memory,
        callers: Callers::Both,
        family: HandlerFamily::BotDomain,
        policy: None,
        safety: READ_SAFETY,
        bot_supported: true,
    },
    ToolSpec {
        name: "mark_seen",
        group: Toolset::Memory,
        callers: Callers::BotOnly,
        family: HandlerFamily::BotDomain,
        policy: None,
        safety: WRITE_IDEMPOTENT,
        bot_supported: true,
    },
    ToolSpec {
        name: "forget_seen",
        group: Toolset::Memory,
        callers: Callers::BotOnly,
        family: HandlerFamily::BotDomain,
        policy: None,
        safety: DESTRUCTIVE_IDEMPOTENT,
        bot_supported: true,
    },
    // ── bots ────────────────────────────────────────────────────────────────
    ToolSpec {
        name: "list_waiting_cards",
        group: Toolset::Bots,
        callers: Callers::GlobalBotOnly,
        family: HandlerFamily::BotDomain,
        policy: None,
        safety: READ_SAFETY,
        bot_supported: true,
    },
    ToolSpec {
        name: "list_bots",
        group: Toolset::Bots,
        callers: Callers::Both,
        family: HandlerFamily::BotDomain,
        policy: None,
        safety: READ_SAFETY,
        bot_supported: true,
    },
    ToolSpec {
        name: "create_bot",
        group: Toolset::Bots,
        callers: Callers::PersonOrGlobalBot,
        family: HandlerFamily::BotDomain,
        policy: None,
        safety: WRITE_IDEMPOTENT,
        bot_supported: true,
    },
    ToolSpec {
        name: "handoff_in_room",
        group: Toolset::Bots,
        callers: Callers::BotOnly,
        family: HandlerFamily::BotDomain,
        policy: None,
        safety: WRITE_IDEMPOTENT,
        bot_supported: true,
    },
    ToolSpec {
        name: "suggest_participant",
        group: Toolset::Bots,
        callers: Callers::BotOnly,
        family: HandlerFamily::BotDomain,
        policy: None,
        safety: WRITE_IDEMPOTENT,
        bot_supported: true,
    },
    ToolSpec {
        name: "message_bot",
        group: Toolset::Bots,
        callers: Callers::Both,
        family: HandlerFamily::BotDomain,
        policy: None,
        safety: WRITE_IDEMPOTENT,
        bot_supported: true,
    },
    ToolSpec {
        name: "list_conversations",
        group: Toolset::Bots,
        callers: Callers::Both,
        family: HandlerFamily::BotDomain,
        policy: None,
        safety: READ_SAFETY,
        bot_supported: true,
    },
    ToolSpec {
        name: "read_conversation",
        group: Toolset::Bots,
        callers: Callers::Both,
        family: HandlerFamily::BotDomain,
        policy: None,
        safety: READ_SAFETY,
        bot_supported: true,
    },
    ToolSpec {
        name: "read_older_messages",
        group: Toolset::Bots,
        callers: Callers::BotOnly,
        family: HandlerFamily::BotDomain,
        policy: None,
        safety: READ_SAFETY,
        bot_supported: true,
    },
    ToolSpec {
        name: "publish_artifact",
        group: Toolset::Bots,
        callers: Callers::BotOnly,
        family: HandlerFamily::BotDomain,
        policy: None,
        safety: WRITE_IDEMPOTENT,
        bot_supported: true,
    },
    ToolSpec {
        name: "open_terminal",
        group: Toolset::Bots,
        callers: Callers::BotOnly,
        family: HandlerFamily::BotDomain,
        policy: None,
        safety: CREATE_NON_IDEMPOTENT,
        bot_supported: true,
    },
];

/// Look up one registered tool by name.
pub fn spec(name: &str) -> Option<&'static ToolSpec> {
    REGISTRY.iter().find(|entry| entry.name == name)
}

/// Group owning `name`, if registered.
pub fn group_of(name: &str) -> Option<Toolset> {
    spec(name).map(|entry| entry.group)
}

/// Every registered tool in `group`, in registration order.
pub fn specs_in_group(group: Toolset) -> impl Iterator<Item = &'static ToolSpec> {
    REGISTRY.iter().filter(move |entry| entry.group == group)
}

/// One eligibility calculation shared by catalog publication and admission
/// (TECHNICAL.final §4.1).
pub fn is_eligible(entry: &ToolSpec, selection: &CatalogSelection) -> bool {
    if !selection.families.contains(entry.family) {
        return false;
    }
    if !selection.capabilities.allows(entry.name) {
        return false;
    }
    if selection.caller != CallerKind::Person && !entry.bot_supported {
        return false;
    }
    if !entry.callers.allows(selection.caller) {
        return false;
    }
    selection.toolsets.contains(entry.group)
}

/// Authorization policy for `WorkspaceToolExecutor::invoke`.
///
/// Includes the internal `mini_app_tool` gateway route alongside registered
/// executor tools so `KoruMcp::mini_app_call` keeps its exact chat-domain gate.
pub(crate) fn tool_policy(name: &str) -> Option<ToolPolicy> {
    if name == "mini_app_tool" {
        return CHAT_READ;
    }
    spec(name).and_then(|entry| entry.policy)
}

pub(crate) fn filter_workspaces(
    mut result: Value,
    access: &WorkspaceAccess,
) -> Result<Value, ToolError> {
    let Some(selected) = access.selected_ids() else {
        return Ok(result);
    };
    let workspaces = result
        .get_mut("workspaces")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| ToolError::invalid("list_workspaces returned an invalid result"))?;
    workspaces.retain(|entry| {
        entry
            .get("id")
            .and_then(Value::as_str)
            .and_then(StoreWorkspaceId::parse)
            .is_some_and(|workspace| selected.contains(&workspace))
    });
    Ok(result)
}

pub(crate) fn empty_search_result() -> Value {
    json!({
        "hits": [],
        "next_offset": null,
        "updating_workspaces": [],
        "corrected_query": null,
    })
}

/// What `list_tasks` answers when this principal may reach no workspace at all.
///
/// **`restarted` is `false` and not absent.** A caller paging with a cursor
/// branches on it, and a missing boolean is a third state nobody wrote a branch
/// for.
pub(crate) fn empty_task_page() -> Value {
    json!({
        "tasks": [],
        "updating_workspaces": [],
        "next_after": null,
        "restarted": false,
    })
}

/// Provider-neutral catalog for Koru AI's `AiToolDispatcher`: explicitly
/// selects `Workspace | Chat | MiniApp` under `HostCapabilities::All`
/// (`is_device() == true`) so new Bot-domain registry entries can never leak
/// into Koru AI as unroutable chat tools, and mini-app definitions are included
/// once without duplicate append paths.
pub fn koru_ai_tool_catalog() -> Vec<WorkspaceTool> {
    koru_ai_tool_catalog_for(false)
}

/// [`koru_ai_tool_catalog`] for a host that does (`true`) or does not hold
/// folders on disk: the folder tools are listed only where they can answer.
pub fn koru_ai_tool_catalog_for(disk_folders: bool) -> Vec<WorkspaceTool> {
    let selection = if disk_folders {
        CatalogSelection::koru_ai().with_disk_folders()
    } else {
        CatalogSelection::koru_ai()
    };
    let mut tools: Vec<WorkspaceTool> = workspace_tool_catalog()
        .into_iter()
        .filter(|tool| spec(&tool.name).is_some_and(|entry| is_eligible(entry, &selection)))
        .collect();
    if koru_features::mini_apps() && selection.families.contains(HandlerFamily::MiniApp) {
        for definition in koru_ai_core::mini_apps::definitions() {
            if spec(&definition.name).is_some_and(|entry| is_eligible(entry, &selection))
                && !tools
                    .iter()
                    .any(|existing| existing.name == definition.name)
            {
                tools.push(WorkspaceTool {
                    name: definition.name,
                    title: definition.title,
                    description: definition.description,
                    input_schema: definition.input_schema,
                    output_schema: definition.output_schema,
                    safety: ToolSafety {
                        read_only: definition.safety.read_only,
                        destructive: definition.safety.destructive,
                        idempotent: definition.safety.idempotent,
                        open_world: definition.safety.open_world,
                    },
                });
            }
        }
    }
    tools
}

/// Provider-neutral catalog for Koru AI's `StoreToolAdapter` alone (`Workspace`
/// handler family only).
pub fn koru_ai_store_catalog() -> Vec<WorkspaceTool> {
    koru_ai_store_catalog_for(false)
}

/// [`koru_ai_store_catalog`] for a host that does (`true`) or does not hold
/// folders on disk.
pub fn koru_ai_store_catalog_for(disk_folders: bool) -> Vec<WorkspaceTool> {
    let selection = if disk_folders {
        CatalogSelection::koru_ai_store().with_disk_folders()
    } else {
        CatalogSelection::koru_ai_store()
    };
    workspace_tool_catalog()
        .into_iter()
        .filter(|tool| spec(&tool.name).is_some_and(|entry| is_eligible(entry, &selection)))
        .collect()
}

/// Whether `name` is an external MCP mini-app tool registered in `MiniApp`.
pub(crate) fn is_mini_app(name: &str) -> bool {
    spec(name).is_some_and(|entry| entry.family == HandlerFamily::MiniApp)
        && mini_apps::NAMES.contains(&name)
}

#[cfg(test)]
mod tests;
