// SPDX-License-Identifier: MPL-2.0

//! The web clipper's library (web clipper TECHNICAL §5, §10).
//!
//! - [`contract`] and [`frame`]: the messages of `web-clip-v1`
//!   (`contracts/web-clip-v1.md`) and their framing.
//! - [`assembly`]: a clip put back together from its chunks, counted as it
//!   arrives.
//! - [`page`]: the clip's page, built by the reader's web entry, and the
//!   Web clips page it goes under.
//! - [`lookup`]: the one lookup rule, which decides where a clip is (D42).
//! - [`publish`]: both published through the Store's batch import, always
//!   asking for both or neither.
//! - [`act`]: Open in Koru and Undo, from the lookup's action column (D39).
//!
//! **No async runtime.** The helper reads messages on one thread and calls
//! the Store through the blocking client; everything here is called from
//! those threads and blocks as they do.

pub mod act;
pub mod assembly;
pub mod contract;
pub mod frame;
pub mod lookup;
pub mod page;
pub mod publish;

#[cfg(test)]
mod tests;
