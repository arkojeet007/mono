// SPDX-License-Identifier: MPL-2.0

//! The published tools in named groups a bridge can be started with.
//!
//! Every agent reads the whole `tools/list` reply into its context at the start
//! of a session, about 20 KB with every tool on. An agent that only works on
//! documents pays for tasks, chats, files and history it never calls, so the
//! bridge takes `--toolsets docs,tasks` and serves only those groups. **Absent,
//! every toolset is on**: the flag only ever narrows.
//!
//! `core` — the documentation and the workspace list — is always on, because
//! no other tool can be called without them. Every tool is in exactly one
//! toolset; `every_published_tool_is_in_exactly_one_toolset` holds the table
//! below to the router. A tool from a toolset that is off is not listed, and a
//! call to it answers a tool result with `isError` that names its toolset and
//! the flag that turns it on, rather than rmcp's bare "tool not found".
//!
//! Koru AI reads [`crate::workspace_tool_catalog`], not this bridge, and filters
//! its eligible tools independently.

use std::fmt;

use rmcp::model::CallToolResult;
use serde_json::json;

use crate::CHAT_TOOL_NAMES;

/// One named group of tools.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Toolset {
    /// `get_documentation` and `list_workspaces`: always on.
    Core,
    /// Find, read, create and edit documents, images and extraction.
    Docs,
    /// Workspace files and a file's note.
    Files,
    /// Saved versions: save, list, compare and restore.
    Versions,
    /// The task list, and changing a task it lists.
    Tasks,
    /// Koru AI chats, read-only.
    Chat,
    /// Native Koru mini apps.
    MiniApps,
    /// Folders on disk a workspace holds (*External folder…*): read, and
    /// written where a folder's owner set it to read and write.
    Folders,
    /// Bot routines, results and review cards.
    Routines,
    /// Bot memory and seen lists.
    Memory,
    /// Bot discovery, creation, messaging, conversations and terminals.
    Bots,
}

impl Toolset {
    /// Every toolset, in the order they are listed and named.
    pub const ALL: [Toolset; 11] = [
        Toolset::Core,
        Toolset::Docs,
        Toolset::Files,
        Toolset::Versions,
        Toolset::Tasks,
        Toolset::Chat,
        Toolset::MiniApps,
        Toolset::Folders,
        Toolset::Routines,
        Toolset::Memory,
        Toolset::Bots,
    ];

    /// The name `--toolsets` takes.
    pub const fn name(self) -> &'static str {
        match self {
            Toolset::Core => "core",
            Toolset::Docs => "docs",
            Toolset::Files => "files",
            Toolset::Versions => "versions",
            Toolset::Tasks => "tasks",
            Toolset::Chat => "chat",
            Toolset::MiniApps => "mini-apps",
            Toolset::Folders => "folders",
            Toolset::Routines => "routines",
            Toolset::Memory => "memory",
            Toolset::Bots => "bots",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|set| set.name() == name)
    }

    /// The external router/mini-app tools this toolset serves (workspace, chat
    /// and mini-app registrations). View, hosted-claim and Bot-domain tools
    /// live in [`crate::registry::REGISTRY`] under their group as well.
    pub fn tools(self) -> &'static [&'static str] {
        match self {
            Toolset::Core => &["get_documentation", "list_workspaces"],
            Toolset::Docs => &[
                "list_documents",
                "search_documents",
                "read_document",
                "create_document",
                "edit_document",
                "create_image_upload",
                "add_image",
                "replace_image",
                "extract_to_document",
            ],
            Toolset::Files => &[
                "list_files",
                "search_files",
                "get_file",
                "read_file",
                "ensure_file_note",
            ],
            Toolset::Versions => &[
                "save_document_version",
                "list_document_versions",
                "compare_document_versions",
                "restore_document_version",
            ],
            Toolset::Tasks => &[
                "list_tasks",
                "list_task_lists",
                "create_task",
                "update_task",
                "delete_task",
                "create_task_list",
                "update_task_list",
            ],
            Toolset::Chat => CHAT_TOOL_NAMES,
            Toolset::MiniApps => crate::mini_apps::NAMES,
            Toolset::Folders => &crate::external_folders::NAMES,
            Toolset::Routines | Toolset::Memory | Toolset::Bots => &[],
        }
    }

    /// The toolset `tool` is in, if it is a registered tool.
    pub fn of(tool: &str) -> Option<Self> {
        crate::registry::group_of(tool)
    }

    const fn bit(self) -> u16 {
        1 << (self as u16)
    }
}

impl fmt::Display for Toolset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// The toolsets one bridge or caller serves. `core` is always among them.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Toolsets {
    on: u16,
}

impl Default for Toolsets {
    fn default() -> Self {
        Self::all()
    }
}

impl Toolsets {
    /// Every toolset: what a bridge serves without `--toolsets`.
    pub const fn all() -> Self {
        let mut on = 0u16;
        let mut index = 0;
        while index < Toolset::ALL.len() {
            on |= Toolset::ALL[index].bit();
            index += 1;
        }
        Self { on }
    }

    /// Default toolset selection for native Koru Bots (Q4/Q7): nine groups
    /// enabled; `versions` and `mini-apps` stay off. `folders` joined on
    /// 2026-12-22, when the user decided a Bot reaches the folders on disk
    /// of the workspace it works in as an agent connected through MCP does.
    pub const fn bot_defaults() -> Self {
        Self {
            on: Toolset::Core.bit()
                | Toolset::Docs.bit()
                | Toolset::Files.bit()
                | Toolset::Tasks.bit()
                | Toolset::Chat.bit()
                | Toolset::Folders.bit()
                | Toolset::Routines.bit()
                | Toolset::Memory.bit()
                | Toolset::Bots.bit(),
        }
    }

    /// Build a selection from explicit toolsets; `core` is always included.
    pub fn from_toolsets(sets: impl IntoIterator<Item = Toolset>) -> Self {
        let mut on = Toolset::Core.bit();
        for set in sets {
            on |= set.bit();
        }
        Self { on }
    }

    /// `--toolsets`' value: comma-separated toolset names, `core` implied. An
    /// unknown or empty name is an error, never skipped — a mistyped name that
    /// was dropped would start a bridge without the tools its user asked for.
    pub fn parse(list: &str) -> Result<Self, String> {
        let mut on = Toolset::Core.bit();
        for name in list.split(',').map(str::trim) {
            if name.is_empty() {
                return Err(format!(
                    "--toolsets needs a comma-separated list of {}",
                    Self::names()
                ));
            }
            let set = Toolset::from_name(name).ok_or_else(|| {
                format!(
                    "unknown toolset {name:?}; the toolsets are {}",
                    Self::names()
                )
            })?;
            on |= set.bit();
        }
        Ok(Self { on })
    }

    fn names() -> String {
        Toolset::ALL.map(Toolset::name).join(", ")
    }

    pub fn contains(self, set: Toolset) -> bool {
        self.on & set.bit() != 0
    }

    pub fn is_all(self) -> bool {
        self == Self::all()
    }

    /// The toolsets that are on, in [`Toolset::ALL`]'s order.
    pub fn enabled(self) -> impl Iterator<Item = Toolset> {
        Toolset::ALL.into_iter().filter(move |set| {
            self.contains(*set) && (*set != Toolset::MiniApps || koru_features::mini_apps())
        })
    }

    /// The toolsets that are off.
    pub fn disabled(self) -> impl Iterator<Item = Toolset> {
        Toolset::ALL.into_iter().filter(move |set| {
            !self.contains(*set) && (*set != Toolset::MiniApps || koru_features::mini_apps())
        })
    }

    /// Why `tool` is not served, when its toolset is off: a tool result with
    /// `isError`, in the `{code, message, details}` shape every other tool
    /// failure has. A result rather than a JSON-RPC error, because an agent
    /// reads a result as the answer to its call and acts on it, where a
    /// protocol error is more often shown as a crash or dropped. `None` for a
    /// tool this bridge serves and for a name that is no tool at all, which the
    /// router answers as it always has.
    pub fn refusal(self, tool: &str) -> Option<CallToolResult> {
        let set = Toolset::of(tool)?;
        if set == Toolset::MiniApps && !koru_features::mini_apps() {
            return Some(CallToolResult::structured_error(json!({
                "code": "mini_app_unavailable",
                "message": "Mini-apps are disabled in this build.",
            })));
        }
        if self.contains(set) {
            return None;
        }
        let mut wanted: Vec<&str> = self
            .enabled()
            .filter(|on| *on != Toolset::Core)
            .map(Toolset::name)
            .collect();
        wanted.push(set.name());
        let wanted = wanted.join(",");
        Some(CallToolResult::structured_error(json!({
            "code": "toolset_disabled",
            "message": format!(
                "{tool} is in the {set} toolset, which this Koru bridge was started without \
                 (toolsets on: {self}). Start it with --toolsets {wanted}, or without \
                 --toolsets for every toolset."
            ),
            "details": {
                "tool": tool,
                "toolset": set.name(),
                "enabled_toolsets": self.enabled().map(Toolset::name).collect::<Vec<_>>(),
                "toolsets_flag": wanted,
            },
        })))
    }

    /// What the server instructions and the contract's table of contents add
    /// when some toolsets are off; nothing when every one is on.
    pub fn note(self) -> Option<String> {
        let off: Vec<&str> = self.disabled().map(Toolset::name).collect();
        if off.is_empty() {
            return None;
        }
        Some(format!(
            "This bridge serves the toolsets {self}; {} {} off, so their tools are not listed \
             and a section about them describes tools this bridge does not serve.",
            off.join(", "),
            if off.len() == 1 { "is" } else { "are" }
        ))
    }
}

impl fmt::Display for Toolsets {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<&str> = self.enabled().map(Toolset::name).collect();
        f.write_str(&names.join(", "))
    }
}

/// Each toolset's share of the `tools/list` reply, in bytes: the sum of its
/// tools as each is published (compacted), plus one separator each. Set at
/// the size measured on 2026-11-02 plus about 10% (measured: core 697, docs
/// measured again when `create_image_upload` and `replace_image` joined `docs`
/// (see MCP.md). Growth past one is a decision to record in MCP.md's table,
/// not a number to bump. `core` and `chat`, all read-only, were raised on
/// 2026-12-03 when every read-only tool began publishing `destructiveHint:
/// false` for OpenAI's app directory (783 and 1,555 bytes measured).
#[cfg(test)]
pub(crate) const BUDGETS: [(Toolset, usize); 11] = [
    (Toolset::Core, 860),
    (Toolset::Docs, 15_010),
    (Toolset::Files, 2_500),
    (Toolset::Versions, 2_250),
    // 7,810 bytes measured 2026-12-06 after adding standalone task and task-list
    // tools (`list_task_lists`, `create_task`, `delete_task`, `create_task_list`,
    // `update_task_list`) and extending `update_task` (+~10% headroom).
    (Toolset::Tasks, 8_600),
    (Toolset::Chat, 1_710),
    // 11,738 bytes measured 2026-11-20, after the document mini apps; preserve
    // normative oneOf branches. The raise is recorded in MCP.md's Toolsets table.
    (Toolset::MiniApps, 12_900),
    // Eight tools over folders on disk, four that read and four that change
    // a folder its owner opened to writing: 4,770 bytes measured 2026-12-22,
    // budgeted at that plus about 10%. It was 2,410 for the four that read.
    // Recorded in MCP.md.
    (Toolset::Folders, 5_250),
    // Measured 2026-12-03 for the supervised M3 external Person Bot surface
    // (`routines`: 512, `memory`: 999, `bots`: 3,201; +<=10% headroom each).
    (Toolset::Routines, 560),
    (Toolset::Memory, 1_095),
    (Toolset::Bots, 3_520),
];

/// What a `tools/list` reply line spends outside its tools: the JSON-RPC
/// envelope, `"tools":[…]`, and the result type and cache hints. 45 bytes
/// measured on 2026-11-02.
#[cfg(test)]
pub(crate) const REPLY_ENVELOPE_BYTES: usize = 100;

/// The view tools' share of the reply ([`crate::apps`]): `show_document`,
/// `read_image` and `watch_document`, listed with `docs` and in no router,
/// so in no toolset's budget above. Measured 2026-11-11 at 1,511 bytes, plus
/// about 10%, as each toolset's is. Until this line they were paid for out of
/// the toolsets' own headroom, which two of them had used all but 42 bytes of.
#[cfg(test)]
pub(crate) const VIEW_TOOLS_BUDGET: usize = 1_650;

/// The complete Bot-default catalog (51 tools: 14 native workspace/chat reads +
/// 2 narrowed native page writes + 5 scoped native task/list writes + 8 for
/// folders on disk + 20 engine tools + 2 gateway tools, including
/// `operation_id` on narrowed native page writes). Raised from 32,000 on
/// 2026-12-22 for the folder tools (the user's decision that a Bot reaches a
/// workspace's folders on disk); recorded in MCP.md.
#[cfg(test)]
pub(crate) const BOT_DEFAULT_BUDGET: usize = 37_000;

/// Full page operations and the ten additional wide-task tools. Raised from
/// 38,000 on 2026-12-22 for the same eight folder tools.
#[cfg(test)]
pub(crate) const BOT_GLOBAL_BUDGET: usize = 43_000;

/// The whole reply with every toolset on: every toolset's budget, the view
/// tools' and the envelope.
#[cfg(test)]
pub(crate) const fn total_budget() -> usize {
    let mut total = REPLY_ENVELOPE_BYTES + VIEW_TOOLS_BUDGET;
    let mut index = 0;
    while index < BUDGETS.len() {
        total += BUDGETS[index].1;
        index += 1;
    }
    total
}

#[cfg(test)]
mod tests;
