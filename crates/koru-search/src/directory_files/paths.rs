// SPDX-License-Identifier: MPL-2.0

use super::{DirectoryPath, IndexError, Result};

/// Membership of canonical, lossless relative path components. Windows slash
/// spellings are equivalent; native receipts supply case, never lowercasing.
pub fn within(path: &DirectoryPath, prefix: &DirectoryPath) -> Result<bool> {
    Ok(replace_prefix(path, prefix, prefix)?.is_some())
}

pub fn replace_prefix(
    path: &DirectoryPath,
    source: &DirectoryPath,
    destination: &DirectoryPath,
) -> Result<Option<DirectoryPath>> {
    encode(path)?;
    encode(source)?;
    encode(destination)?;
    fn replaced<T: Copy + Eq>(
        path: &[T],
        source: &[T],
        destination: &[T],
        separator: impl Fn(&T) -> bool,
        slash: T,
    ) -> Option<Vec<T>> {
        let path: Vec<_> = path.split(&separator).collect();
        let source: Vec<_> = source.split(&separator).collect();
        if !path.starts_with(&source) {
            return None;
        }
        let mut result = destination.to_vec();
        for component in &path[source.len()..] {
            result.push(slash);
            result.extend_from_slice(component);
        }
        Some(result)
    }
    Ok(match (path, source, destination) {
        (
            DirectoryPath::UnixBytes(path),
            DirectoryPath::UnixBytes(source),
            DirectoryPath::UnixBytes(destination),
        ) => replaced(path, source, destination, |unit| *unit == b'/', b'/')
            .map(DirectoryPath::UnixBytes),
        (
            DirectoryPath::WindowsWide(path),
            DirectoryPath::WindowsWide(source),
            DirectoryPath::WindowsWide(destination),
        ) => replaced(
            path,
            source,
            destination,
            |unit| matches!(*unit, 47 | 92),
            92,
        )
        .map(DirectoryPath::WindowsWide),
        _ => None,
    })
}

/// A tagged, lossless key. This is not an OS path conversion and is testable on
/// either platform, including Unix non-UTF-8 and Windows unpaired surrogates.
pub(super) fn encode(path: &DirectoryPath) -> Result<Vec<u8>> {
    let (units, windows): (Vec<u32>, bool) = match path {
        DirectoryPath::UnixBytes(v) => (v.iter().map(|b| u32::from(*b)).collect(), false),
        DirectoryPath::WindowsWide(v) => (v.iter().map(|b| u32::from(*b)).collect(), true),
    };
    let separator = |u: u32| u == 47 || windows && u == 92;
    if units.is_empty()
        || units.len() > 32768
        || units.contains(&0)
        || units.first().is_some_and(|u| separator(*u))
        || windows && units.contains(&58)
        || units
            .split(|u| separator(*u))
            .any(|p| p.is_empty() || p == [46] || p == [46, 46])
    {
        return Err(IndexError::Invalid("expected a bounded relative file path"));
    }
    let mut bytes = Vec::new();
    match path {
        DirectoryPath::UnixBytes(v) => {
            bytes.push(0);
            bytes.extend(v);
        }
        DirectoryPath::WindowsWide(v) => {
            bytes.push(1);
            for u in v {
                bytes.extend(u.to_le_bytes());
            }
        }
    }
    Ok(bytes)
}

pub(super) fn decode(bytes: &[u8]) -> Result<DirectoryPath> {
    match bytes.split_first() {
        Some((0, rest)) => Ok(DirectoryPath::UnixBytes(rest.to_vec())),
        Some((1, rest)) if rest.len() % 2 == 0 => Ok(DirectoryPath::WindowsWide(
            rest.chunks_exact(2)
                .map(|b| u16::from_le_bytes([b[0], b[1]]))
                .collect(),
        )),
        _ => Err(IndexError::Invalid("corrupt relative path")),
    }
}
