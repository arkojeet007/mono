// SPDX-License-Identifier: MPL-2.0

//! Pure, host-fed Git layer for Koru Projects.
//!
//! This crate owns no processes, no filesystem calls and no async runtime.
//! It constructs hardened `git` invocations, parses Git's machine-readable
//! (`-z` / `--porcelain`) outputs, and exposes the [`GitRunner`] seam that
//! `koru-session-host` implements against the person's installed `git` binary
//! and tests implement in memory.

pub mod commands;
pub mod names;
pub mod parse;
pub mod runner;

pub use commands::*;
pub use names::*;
pub use parse::*;
pub use runner::*;

#[cfg(test)]
mod tests;
