// SPDX-License-Identifier: MPL-2.0
//! Metrics reads and purge share one definition of settled work.
use crate::{Error, messages::Person};
use koru_ai_core::bots::*;
use rusqlite::{Connection, OptionalExtension, params};
use uuid::Uuid;
mod archive;
mod live;
pub(crate) mod project;
mod query;
mod window;
pub(crate) use live::live;
pub(crate) use query::value;
pub(crate) use query::{Snapshot, history, page};
#[cfg(test)]
mod tests;
pub(crate) use archive::archive_departing;
use project::*;

const SOURCES: [&str; 6] = [
    "main_chat",
    "side_chat",
    "assigned_thread",
    "room",
    "routine_scheduled",
    "routine_manual",
];
const TOOLS: [&str; 7] = [
    "command_execution",
    "file_change",
    "mcp_tool",
    "dynamic_tool",
    "web_search",
    "image_generation",
    "other",
];

pub(crate) fn sanitize_metrics_model(raw: &str) -> Option<String> {
    let valid = raw.len() <= 128
        && !raw.contains("..")
        && raw.split('/').count() <= 2
        && raw.split('/').all(|s| {
            s.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        });
    valid.then(|| raw.to_owned())
}
