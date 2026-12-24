// SPDX-License-Identifier: MPL-2.0

//! Raw component matching preserves Unix bytes and UTF16.
//! Canonical source/target identity comes from the native adapter, never casing guesses.
use super::session::FileTabRef;
use koru_api_client::directory_roots::{DirectoryPath, DirectoryTarget};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mutation {
    Create(koru_api_client::directory_roots::CreateDirectoryEntry),
    Rename {
        entry: koru_api_client::directory_roots::RenameDirectoryEntry,
        subtree: bool,
    },
    /// Move the entry to the system's Recycle Bin; `subtree` is whether it
    /// is a folder, whose contents go with it.
    Recycle {
        entry: koru_api_client::directory_roots::RecycleDirectoryEntry,
        subtree: bool,
    },
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MutationRequest {
    pub origin: uuid::Uuid,
    pub request: u64,
    pub workspace: koru_core::WorkspaceId,
    pub mutation: Mutation,
}
#[derive(Clone, Debug)]
pub enum MutationResult {
    Created(koru_api_client::directory_roots::DirectoryEntryInfo),
    Renamed(koru_api_client::directory_roots::DirectoryRenameResult),
    Recycled(koru_api_client::directory_roots::DirectoryRecycleResult),
}
#[derive(Clone, Debug)]
pub struct MutationFailure {
    pub message: String,
    pub unconfirmed: bool,
}

pub fn remap(
    target: &DirectoryTarget,
    source: &DirectoryTarget,
    destination: &DirectoryTarget,
    subtree: bool,
) -> Option<DirectoryTarget> {
    if target.root != source.root || source.root != destination.root {
        return None;
    }
    for item in [target, source, destination] {
        FileTabRef::new(item.root, item.relative.clone())?;
    }
    let relative = match (&target.relative, &source.relative, &destination.relative) {
        (
            DirectoryPath::UnixBytes(path),
            DirectoryPath::UnixBytes(from),
            DirectoryPath::UnixBytes(to),
        ) => DirectoryPath::UnixBytes(units(path, from, to, subtree, |unit| *unit == b'/')?),
        (
            DirectoryPath::WindowsWide(path),
            DirectoryPath::WindowsWide(from),
            DirectoryPath::WindowsWide(to),
        ) => DirectoryPath::WindowsWide(units(path, from, to, subtree, |unit| {
            matches!(*unit, 47 | 92)
        })?),
        _ => return None,
    };
    Some(DirectoryTarget {
        root: target.root,
        relative,
    })
}

fn units<T: Eq + Copy>(
    path: &[T],
    from: &[T],
    to: &[T],
    subtree: bool,
    separator: impl Fn(&T) -> bool + Copy,
) -> Option<Vec<T>> {
    let path_parts: Vec<_> = path.split(separator).collect();
    let from_parts: Vec<_> = from.split(separator).collect();
    if path_parts.len() < from_parts.len()
        || (!subtree && path_parts.len() != from_parts.len())
        || !path_parts.iter().zip(&from_parts).all(|(a, b)| a == b)
    {
        return None;
    }
    let end = path
        .iter()
        .enumerate()
        .filter(|(_, unit)| separator(unit))
        .nth(from_parts.len() - 1)
        .map_or(path.len(), |(at, _)| at);
    let mut renamed = to.to_vec();
    renamed.extend_from_slice(&path[end..]);
    Some(renamed)
}

#[cfg(test)]
mod tests;
