// SPDX-License-Identifier: MPL-2.0

use crate::{Fault, Resolved, read_edited, resolve_candidates};
use std::path::Path;

pub const ASSIGNED_RELATIVE_PATH: &str = "docs/prompts/assigned-bot.md";
pub const ASSIGNED_SOURCE_PATH: &str = "crates/koru-delegate-preamble/assigned-bot.md";
pub const ASSIGNED_BUNDLED: &str = include_str!("../assigned-bot.md");

/// Resolve additional instructions for an assigned conversation on the
/// session thread. The common session override remains independent.
pub fn resolve_assigned(installation_dir: &Path) -> Resolved {
    #[cfg(debug_assertions)]
    let source = Some(Path::new(env!("CARGO_MANIFEST_DIR")).join("assigned-bot.md"));
    #[cfg(not(debug_assertions))]
    let source: Option<std::path::PathBuf> = None;
    resolve_with(installation_dir, source.as_deref(), read_edited)
}

fn resolve_with(
    installation: &Path,
    source: Option<&Path>,
    read: impl FnMut(&Path) -> Result<String, Fault>,
) -> Resolved {
    resolve_candidates(
        [
            Some(installation.join(ASSIGNED_RELATIVE_PATH)),
            source.map(Path::to_owned),
        ]
        .into_iter()
        .flatten(),
        ASSIGNED_BUNDLED,
        read,
    )
}

#[cfg(test)]
mod tests;
