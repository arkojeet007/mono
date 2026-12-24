// SPDX-License-Identifier: MPL-2.0

//! Pure file-tab tokens for the existing local session file. This module owns
//! no storage and never resolves a path. The root registry remains authoritative.
//!
//! The complete tagged payload is percent-encoded using the session codec's
//! unreserved alphabet (`A-Z a-z 0-9 - _ .`). `u8:` carries raw Unix/UTF-8
//! bytes; `w16:` carries UTF-16LE bytes, including unpaired surrogate units.
//! Encoding the tag colon also prevents a numeric filename from being mistaken
//! for the existing `:<scroll>` suffix. There are no absolute paths or buffers.

use koru_store_core::directory_roots::{DirectoryPath, DirectoryRootId};

pub const MAX_RECENT_FILES: usize = 8;

/// How many mentioned folders the device remembers. Far more than a person
/// mentions; a bound so the settings line cannot grow without one.
pub const MAX_FOLDER_MENTIONS: usize = 2048;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FileTabRef {
    root: DirectoryRootId,
    relative_path: DirectoryPath,
}

impl FileTabRef {
    pub fn new(root: DirectoryRootId, relative_path: DirectoryPath) -> Option<Self> {
        valid_relative(&relative_path).then_some(Self {
            root,
            relative_path,
        })
    }

    pub fn root(&self) -> DirectoryRootId {
        self.root
    }

    pub fn relative_path(&self) -> &DirectoryPath {
        &self.relative_path
    }

    pub fn into_parts(self) -> (DirectoryRootId, DirectoryPath) {
        (self.root, self.relative_path)
    }

    pub fn to_storage(&self) -> String {
        let mut payload = Vec::new();
        match &self.relative_path {
            DirectoryPath::UnixBytes(bytes) => {
                payload.extend_from_slice(b"u8:");
                payload.extend_from_slice(bytes);
            }
            DirectoryPath::WindowsWide(units) => {
                payload.extend_from_slice(b"w16:");
                for unit in units {
                    payload.extend_from_slice(&unit.to_le_bytes());
                }
            }
        }
        format!("dirfile:{}|path={}", self.root, percent_encode(&payload))
    }

    pub fn parse(token: &str) -> Option<Self> {
        let (root, encoded) = token.strip_prefix("dirfile:")?.split_once("|path=")?;
        let root = DirectoryRootId::parse(root)?;
        let payload = percent_decode(encoded)?;
        let relative_path = if let Some(bytes) = payload.strip_prefix(b"u8:") {
            DirectoryPath::UnixBytes(bytes.to_vec())
        } else if let Some(bytes) = payload.strip_prefix(b"w16:") {
            if bytes.len() % 2 != 0 {
                return None;
            }
            DirectoryPath::WindowsWide(
                bytes
                    .chunks_exact(2)
                    .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                    .collect(),
            )
        } else {
            return None;
        };
        Self::new(root, relative_path)
    }
}

/// Independent of the native DocumentId recents. Ordering is most-recent first;
/// unknown roots are removed only against a successfully loaded registry.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecentFiles(Vec<FileTabRef>);

impl RecentFiles {
    pub fn as_slice(&self) -> &[FileTabRef] {
        &self.0
    }

    pub fn record(&mut self, file: FileTabRef) {
        self.0.retain(|old| old != &file);
        self.0.insert(0, file);
        self.0.truncate(MAX_RECENT_FILES);
    }

    pub fn remove_root(&mut self, root: DirectoryRootId) {
        self.0.retain(|file| file.root != root);
    }

    pub fn remap(
        &mut self,
        source: &koru_api_client::directory_roots::DirectoryTarget,
        destination: &koru_api_client::directory_roots::DirectoryTarget,
        subtree: bool,
    ) {
        let mut seen = std::collections::HashSet::new();
        for file in &mut self.0 {
            let target = koru_api_client::directory_roots::DirectoryTarget {
                root: file.root,
                relative: file.relative_path.clone(),
            };
            if let Some(mapped) = super::rename::remap(&target, source, destination, subtree) {
                file.relative_path = mapped.relative;
            }
        }
        self.0.retain(|file| seen.insert(file.clone()));
    }

    pub fn retain_known_roots(&mut self, mut known: impl FnMut(DirectoryRootId) -> bool) {
        self.0.retain(|file| known(file.root));
    }
    pub fn forget_entry(
        &mut self,
        source: &koru_api_client::directory_roots::DirectoryTarget,
        subtree: bool,
    ) {
        self.0.retain(|file| {
            super::rename::remap(
                &koru_api_client::directory_roots::DirectoryTarget {
                    root: file.root,
                    relative: file.relative_path.clone(),
                },
                source,
                source,
                subtree,
            )
            .is_none()
        });
    }

    pub fn to_storage(&self) -> String {
        self.0
            .iter()
            .map(FileTabRef::to_storage)
            .collect::<Vec<_>>()
            .join(",")
    }

    pub fn parse(value: &str) -> Self {
        let mut files = Vec::new();
        for file in value
            .split(',')
            .filter_map(|token| FileTabRef::parse(token.trim()))
        {
            if !files.contains(&file) {
                files.push(file);
            }
            if files.len() == MAX_RECENT_FILES {
                break;
            }
        }
        Self(files)
    }
}

/// **The folders on disk this device's documents mention**, each under the
/// random id its pill carries (`koru_core::attributes::ROLE_DIRECTORY_FOLDER`).
///
/// A document holds the id and the folder's name and nothing else: where the
/// folder is belongs to this installation and never syncs. This table is the
/// other half, kept in the local settings file beside the file recents. One
/// row per folder, newest first; a row whose attached folder is removed goes
/// with it, and a row follows a rename or a move made in Koru.
///
/// The attached folder itself is a row with an empty path, which a file's
/// token cannot spell, so a row is `<id>=dirfolder:<root>` or
/// `<id>=dirfolder:<root>|path=<the file token's path encoding>`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FolderMentions(
    Vec<(
        uuid::Uuid,
        koru_api_client::directory_roots::DirectoryTarget,
    )>,
);

impl FolderMentions {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Every mentioned folder with its id, newest first.
    pub fn iter(
        &self,
    ) -> impl Iterator<
        Item = (
            uuid::Uuid,
            &koru_api_client::directory_roots::DirectoryTarget,
        ),
    > {
        self.0.iter().map(|(id, folder)| (*id, folder))
    }

    /// The folder a pill's id names, if this device made that mention.
    pub fn get(
        &self,
        id: uuid::Uuid,
    ) -> Option<&koru_api_client::directory_roots::DirectoryTarget> {
        self.0
            .iter()
            .find_map(|(known, folder)| (*known == id).then_some(folder))
    }

    /// The id `folder` is already mentioned under.
    pub fn id_of(
        &self,
        folder: &koru_api_client::directory_roots::DirectoryTarget,
    ) -> Option<uuid::Uuid> {
        self.0
            .iter()
            .find_map(|(id, known)| (known == folder).then_some(*id))
    }

    /// Remember that `id` names `folder`. `false` for a path that is not a
    /// plain path inside its attached folder, and for a row already here.
    /// One row per folder and per id: the older row gives way.
    pub fn record(
        &mut self,
        id: uuid::Uuid,
        folder: koru_api_client::directory_roots::DirectoryTarget,
    ) -> bool {
        if !valid_folder(&folder.relative) || self.get(id) == Some(&folder) {
            return false;
        }
        self.0
            .retain(|(known, target)| *known != id && target != &folder);
        self.0.insert(0, (id, folder));
        self.0.truncate(MAX_FOLDER_MENTIONS);
        true
    }

    pub fn remove_root(&mut self, root: DirectoryRootId) {
        self.0.retain(|(_, folder)| folder.root != root);
    }

    pub fn retain_known_roots(&mut self, mut known: impl FnMut(DirectoryRootId) -> bool) {
        self.0.retain(|(_, folder)| known(folder.root));
    }

    /// A folder was renamed or moved in Koru: its mentions, and those of the
    /// folders inside it, follow it.
    pub fn remap(
        &mut self,
        source: &koru_api_client::directory_roots::DirectoryTarget,
        destination: &koru_api_client::directory_roots::DirectoryTarget,
        subtree: bool,
    ) {
        for (_, folder) in &mut self.0 {
            if let Some(mapped) = super::rename::remap(folder, source, destination, subtree) {
                *folder = mapped;
            }
        }
    }

    pub fn to_storage(&self) -> String {
        self.0
            .iter()
            .map(|(id, folder)| format!("{id}={}", folder_token(folder)))
            .collect::<Vec<_>>()
            .join(",")
    }

    pub fn parse(value: &str) -> Self {
        let mut mentions = Self::default();
        // Written newest first, and `record` puts the newest first.
        for row in value.split(',').rev() {
            let Some((id, token)) = row.trim().split_once('=') else {
                continue;
            };
            if let (Ok(id), Some(folder)) = (uuid::Uuid::parse_str(id), parse_folder_token(token)) {
                mentions.record(id, folder);
            }
        }
        mentions
    }
}

/// **A folder on disk as one token of the session file**: `dirfolder:<root>`
/// for an attached folder itself, `dirfolder:<root>|path=<the file token's
/// path encoding>` for a folder inside it. The mentions table and the
/// Library's view choices ([`crate::library_view`]) spell a folder this way.
pub(crate) fn folder_token(folder: &koru_api_client::directory_roots::DirectoryTarget) -> String {
    let mut token = format!("dirfolder:{}", folder.root);
    if !is_empty(&folder.relative) {
        token.push_str("|path=");
        token.push_str(&encode_path(&folder.relative));
    }
    token
}

/// The folder a [`folder_token`] names; `None` for anything else, and for a
/// path that is not a plain path inside its attached folder.
pub(crate) fn parse_folder_token(
    token: &str,
) -> Option<koru_api_client::directory_roots::DirectoryTarget> {
    let token = token.strip_prefix("dirfolder:")?;
    let (root, relative) = match token.split_once("|path=") {
        Some((root, encoded)) => (root, decode_path(encoded)?),
        None => (token, empty_path()),
    };
    let root = DirectoryRootId::parse(root)?;
    valid_folder(&relative)
        .then_some(koru_api_client::directory_roots::DirectoryTarget { root, relative })
}

/// The path of an attached folder itself, in this platform's spelling.
fn empty_path() -> DirectoryPath {
    DirectoryPath::from_path(std::path::Path::new(""))
}

fn is_empty(path: &DirectoryPath) -> bool {
    match path {
        DirectoryPath::UnixBytes(bytes) => bytes.is_empty(),
        DirectoryPath::WindowsWide(units) => units.is_empty(),
    }
}

/// The attached folder itself, or a plain path inside it.
fn valid_folder(path: &DirectoryPath) -> bool {
    is_empty(path) || valid_relative(path)
}

fn encode_path(path: &DirectoryPath) -> String {
    let mut payload = Vec::new();
    match path {
        DirectoryPath::UnixBytes(bytes) => {
            payload.extend_from_slice(b"u8:");
            payload.extend_from_slice(bytes);
        }
        DirectoryPath::WindowsWide(units) => {
            payload.extend_from_slice(b"w16:");
            for unit in units {
                payload.extend_from_slice(&unit.to_le_bytes());
            }
        }
    }
    percent_encode(&payload)
}

fn decode_path(encoded: &str) -> Option<DirectoryPath> {
    let payload = percent_decode(encoded)?;
    if let Some(bytes) = payload.strip_prefix(b"u8:") {
        Some(DirectoryPath::UnixBytes(bytes.to_vec()))
    } else if let Some(bytes) = payload.strip_prefix(b"w16:") {
        (bytes.len() % 2 == 0).then(|| {
            DirectoryPath::WindowsWide(
                bytes
                    .chunks_exact(2)
                    .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                    .collect(),
            )
        })
    } else {
        None
    }
}

fn unreserved(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.')
}

fn percent_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(bytes.len());
    for &byte in bytes {
        if unreserved(byte) {
            out.push(char::from(byte));
        } else {
            out.push('%');
            out.push(char::from(HEX[usize::from(byte >> 4)]));
            out.push(char::from(HEX[usize::from(byte & 15)]));
        }
    }
    out
}

fn percent_decode(text: &str) -> Option<Vec<u8>> {
    fn hex(byte: u8) -> Option<u8> {
        match byte {
            b'0'..=b'9' => Some(byte - b'0'),
            b'A'..=b'F' => Some(byte - b'A' + 10),
            b'a'..=b'f' => Some(byte - b'a' + 10),
            _ => None,
        }
    }
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        if byte == b'%' {
            out.push((hex(*bytes.get(at + 1)?)? << 4) | hex(*bytes.get(at + 2)?)?);
            at += 3;
        } else if unreserved(byte) {
            out.push(byte);
            at += 1;
        } else {
            return None;
        }
    }
    Some(out)
}

fn valid_relative(path: &DirectoryPath) -> bool {
    fn normal(component: &[u16]) -> bool {
        !component.is_empty()
            && component != [u16::from(b'.')]
            && component != [u16::from(b'.'), u16::from(b'.')]
    }
    match path {
        DirectoryPath::UnixBytes(bytes) => {
            !bytes.is_empty()
                && !bytes.contains(&0)
                && bytes
                    .split(|byte| *byte == b'/')
                    .all(|part| !part.is_empty() && part != b"." && part != b"..")
        }
        DirectoryPath::WindowsWide(units) => {
            // A drive prefix (including drive-relative C:foo) or stream suffix
            // is not a root-relative file. Both Windows separators delimit
            // components; a Unix backslash remains an ordinary filename byte.
            !units.is_empty()
                && !units.contains(&0)
                && !units.contains(&u16::from(b':'))
                && units.split(|unit| matches!(*unit, 47 | 92)).all(normal)
        }
    }
}

#[cfg(test)]
#[path = "session/tests.rs"]
mod tests;
