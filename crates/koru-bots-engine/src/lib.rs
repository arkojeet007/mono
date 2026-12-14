// SPDX-License-Identifier: MPL-2.0

//! The Bots engine's device-local authority. Workers reach it over IPC;
//! this crate never opens a Store or starts a coding agent on a request thread.

pub mod attachments;
pub mod authority;
pub mod bot_database;
pub mod bot_worker;
pub mod capacity;
pub mod carrier;
#[cfg(all(feature = "guest-qualification", target_os = "linux"))]
pub mod cloud_clock;
#[cfg(any(test, all(feature = "guest-qualification", target_os = "linux")))]
mod cloud_result;
#[cfg(any(
    all(feature = "guest-qualification", target_os = "linux"),
    all(feature = "cloud-bot-preview", windows)
))]
mod cloud_requests;
#[cfg(all(feature = "cloud-bot-preview", windows, not(test)))]
mod cloud_route;
pub mod configuration;
pub mod creation;
mod database;
pub mod door;
mod error;
pub mod folders;
pub mod handoff;
pub mod launcher;
mod limits;
pub mod messages;
mod metrics;
pub mod observations;
pub mod open_terminal;
pub mod operations;
pub mod own_tools;
mod ownership;
pub mod person;
pub mod questions;
pub mod references;
#[cfg(all(feature = "guest-qualification", target_os = "linux"))]
pub mod resident_fixture;
pub mod routines;
pub mod seen;
#[cfg(any(test, feature = "provider-runtime"))]
pub mod sessions;
#[cfg(feature = "guest-qualification")]
pub mod transfer_fixture;
pub mod worker;
pub mod workspace;

pub use database::{DATABASE_NAME, Database, Diagnostic, Status, inspect};
pub use error::Error;
pub use ownership::claim_root;
