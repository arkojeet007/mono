// SPDX-License-Identifier: MPL-2.0

//! Local directory-root presentation adapters. Roots remain local filesystem
//! bindings, separate from native documents and Composer attachment grants.

pub mod rename;
pub mod session;
pub mod text;

/// A single activation message, lossless and safe for paths containing spaces
/// or newlines. Deserialization does not grant filesystem access.
pub fn encode_activation_path(path: &std::path::Path) -> String {
    serde_json::to_string(&koru_store_core::directory_roots::DirectoryPath::from_path(
        path,
    ))
    .expect("native path serializes")
}

pub fn decode_activation_path(message: &str) -> Option<std::path::PathBuf> {
    let path: koru_store_core::directory_roots::DirectoryPath =
        serde_json::from_str(message).ok()?;
    let path = path.to_path_buf().ok()?;
    path.is_absolute().then_some(path)
}

#[cfg(test)]
mod tests;
