// SPDX-License-Identifier: MPL-2.0

//! Hostable Koru AI server boundary.
//!
//! The bounded worker and optional standalone transport are implemented in
//! Workstream 1C after the persistence adapter is real.

use std::path::PathBuf;

mod attachments;
pub use attachments::{CheckedAttachment, check_attachment};
mod bots;
#[cfg(any(test, feature = "fixtures"))]
#[doc(hidden)]
pub mod fixtures;
pub use bots::BotAuthorityAdapter;
mod chat_tools;
mod mini_apps;
mod store_context;
mod store_tools;
#[cfg(feature = "test-support")]
pub use chat_tools::scripted_native_creation;
#[cfg(feature = "test-support")]
pub use chat_tools::scripted_native_refinement;
#[cfg(feature = "test-support")]
pub use chat_tools::{scripted_mcp_creation, scripted_mcp_refinement};
mod worker;

pub use chat_tools::{AiToolDispatcher, ChatToolAdapter, invoke_profile_chat_tool};
pub use store_context::StoreContextAdapter;
pub use store_tools::pinned::{PinnedPage, PinnedReadError, PinnedUnavailable, read_pinned_page};
pub use store_tools::{
    NativePageEditScope, NativeStoreAuthority, PageProof, StoreToolAdapter, apply_page_edit,
    native_document_title, native_folder_store_backend, native_page_store_backend,
    native_store_backend, native_task_store_backend, page_present, prove_page_edit,
};
pub use worker::catalog::validate_agent_model_catalog;
pub use worker::{
    AiWorker, AiWorkerClient, AiWorkerInfo, WORKER_COMMAND_CAPACITY, WorkerConfig, WorkerError,
    WorkerExit, WorkerHandle, WorkerStatus,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerConfig {
    pub root: PathBuf,
    pub channel: String,
}

impl ServerConfig {
    pub fn new(root: PathBuf, channel: impl Into<String>) -> Self {
        Self {
            root,
            channel: channel.into(),
        }
    }

    pub fn database_path(&self) -> PathBuf {
        self.root.join(koru_ai_sqlite::DATABASE_FILE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_root_owns_exactly_one_ai_database() {
        let config = ServerConfig::new(PathBuf::from("ai"), "internal-debug");
        assert_eq!(config.database_path(), PathBuf::from("ai").join("ai.db"));
    }
}
