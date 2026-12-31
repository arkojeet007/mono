// SPDX-License-Identifier: MPL-2.0

//! Putting a clip back together from its chunks (`web-clip-v1` §3).
//!
//! **Counted as it arrives.** Every chunk is checked against the limits
//! before its bytes are kept, so what this holds is bounded by the limits and
//! never by what a page chooses to send (TECHNICAL §10).

use std::collections::BTreeMap;

use base64::Engine as _;
use uuid::Uuid;

use crate::contract::{Begin, Chunk, Code, Commit, ListedPicture, Part};

/// Markdown is cut by the extension at this many bytes (D17); more is a
/// fault in the sender.
pub const MAX_MARKDOWN_BYTES: usize = 8 * 1024 * 1024;
/// A picture address longer than this is not carried (D40).
pub const MAX_ADDRESS_BYTES: usize = 8 * 1024;
/// At most this many pictures a clip.
pub const MAX_PICTURES: u32 = 200;
/// One chunk's decoded payload.
pub const MAX_CHUNK_PAYLOAD_BYTES: usize = 256 * 1024;
/// The picture list's own bound: 200 entries of the longest address, with
/// room for their fields. More is a fault in the sender.
pub const MAX_PICTURE_LIST_BYTES: usize = 2 * 1024 * 1024;

/// One part as it arrives.
#[derive(Default)]
struct Incoming {
    bytes: Vec<u8>,
    next_seq: u32,
    finished: bool,
}

impl Incoming {
    fn take(&mut self, chunk: &Chunk, limit: usize, over: Code) -> Result<(), Code> {
        if self.finished || chunk.seq != self.next_seq {
            return Err(Code::Protocol);
        }
        let payload = base64::engine::general_purpose::STANDARD
            .decode(chunk.data.as_bytes())
            .map_err(|_| Code::Protocol)?;
        if payload.len() > MAX_CHUNK_PAYLOAD_BYTES {
            return Err(Code::Protocol);
        }
        if self.bytes.len() + payload.len() > limit {
            return Err(over);
        }
        self.bytes.extend_from_slice(&payload);
        self.next_seq += 1;
        self.finished = chunk.last;
        Ok(())
    }
}

/// A clip being received, from `begin` to `commit`.
pub struct Assembly {
    begin: Begin,
    markdown: Incoming,
    picture_list: Incoming,
}

/// Everything the page sent, after `commit`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Capture {
    pub begin: Begin,
    pub markdown: String,
    /// The pictures the list names, by index. An index below
    /// `begin.picture_count` that is not here was not carried (its address
    /// was over the limit, D40), and counts as missing.
    pub listed: BTreeMap<u32, ListedPicture>,
    pub commit: Commit,
}

impl Assembly {
    pub fn new(begin: Begin) -> Self {
        Self {
            begin,
            markdown: Incoming::default(),
            picture_list: Incoming::default(),
        }
    }

    pub fn clip_id(&self) -> Uuid {
        self.begin.clip_id
    }

    /// Take one chunk. Refused: a chunk for another clip, out of order,
    /// repeated or after its part's last, data that is not base64, a part
    /// slice 1 does not carry, and more than the limits allow.
    pub fn chunk(&mut self, chunk: &Chunk) -> Result<(), Code> {
        if chunk.clip_id != self.begin.clip_id {
            return Err(Code::Protocol);
        }
        match chunk.part {
            Part::Markdown => self
                .markdown
                .take(chunk, MAX_MARKDOWN_BYTES, Code::TooLarge),
            Part::PictureList => {
                self.picture_list
                    .take(chunk, MAX_PICTURE_LIST_BYTES, Code::TooLarge)
            }
            // Slice 1 keeps no pictures (D29): the page sends none.
            Part::Picture => Err(Code::Protocol),
        }
    }

    /// `commit`: every part must be whole, the Markdown UTF-8 once joined,
    /// and the picture list well formed.
    pub fn finish(self, commit: Commit) -> Result<Capture, Code> {
        if commit.clip_id != self.begin.clip_id {
            return Err(Code::Protocol);
        }
        let started = |part: &Incoming| part.next_seq > 0;
        let whole = |part: &Incoming| !started(part) || part.finished;
        if !whole(&self.markdown) || !whole(&self.picture_list) {
            return Err(Code::Protocol);
        }
        let markdown = String::from_utf8(self.markdown.bytes).map_err(|_| Code::Protocol)?;
        let listed = if started(&self.picture_list) {
            picture_list(&self.picture_list.bytes, self.begin.picture_count)?
        } else {
            BTreeMap::new()
        };
        Ok(Capture {
            begin: self.begin,
            markdown,
            listed,
            commit,
        })
    }
}

/// Read the joined picture list. Entries are in index order, below the
/// count `begin` gave, each address within its limit. Past
/// [`MAX_PICTURES`] the list stops being read and the rest count missing.
fn picture_list(bytes: &[u8], picture_count: u32) -> Result<BTreeMap<u32, ListedPicture>, Code> {
    let entries: Vec<ListedPicture> = serde_json::from_slice(bytes).map_err(|_| Code::Protocol)?;
    let mut listed = BTreeMap::new();
    let mut previous: Option<u32> = None;
    for entry in entries {
        if entry.index >= picture_count
            || previous.is_some_and(|previous| entry.index <= previous)
            || entry.url.len() > MAX_ADDRESS_BYTES
        {
            return Err(Code::Protocol);
        }
        previous = Some(entry.index);
        listed.insert(entry.index, entry);
        // The list stops being read after 200 entries, whatever their
        // indexes (contract §3): the rest count missing. The extension lists
        // only addresses it can carry, so an entry's index may be past 199.
        if listed.len() == MAX_PICTURES as usize {
            break;
        }
    }
    Ok(listed)
}
