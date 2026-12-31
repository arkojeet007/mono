// SPDX-License-Identifier: MPL-2.0

//! The messages of `web-clip-v1` (`contracts/web-clip-v1.md`), as types.
//!
//! **Decoding is the first check.** A message that does not decode into one
//! of these types — an unknown `type`, a clip id that is not a UUID, a value
//! outside an enumeration — is answered `error` with [`Code::Protocol`].
//! Unknown *fields* are ignored, as the contract says, so a later extension
//! can add one without breaking this helper.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// The protocol this build speaks. Both sides state theirs; the lower wins.
pub const PROTOCOL: u32 = 1;

/// The most `recheck` entries one `hello` may carry (D19).
pub const MAX_RECHECK: usize = 20;

// ------------------------------------------------------------ from the browser

/// Every message the extension sends.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FromExtension {
    Hello(Hello),
    Begin(Begin),
    Chunk(Chunk),
    Commit(Commit),
    Cancel(Cancel),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    pub protocol: u32,
    pub extension_version: String,
    pub browser: Browser,
    #[serde(default)]
    pub purpose: Purpose,
    pub clip_id: Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub koru_store: Option<String>,
    #[serde(default)]
    pub recheck: Vec<Recheck>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Browser {
    Chrome,
    Edge,
    Firefox,
    Safari,
}

/// What a port was opened for (D39). Open in Koru and Undo are each one
/// `hello` on a port of their own, answered once.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Purpose {
    #[default]
    Save,
    Open,
    Undo,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recheck {
    pub clip_id: Uuid,
    pub workspace_id: Uuid,
    pub koru_store: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Begin {
    pub clip_id: Uuid,
    pub workspace_id: Uuid,
    /// The browser's time at the click, in milliseconds since the Unix epoch.
    pub clicked_at: i64,
    pub kind: Kind,
    pub url: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub site_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published: Option<String>,
    #[serde(default)]
    pub lang: String,
    #[serde(default)]
    pub dir: Dir,
    pub still_loading: bool,
    pub text_cut: bool,
    pub picture_count: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Article,
    Link,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Dir {
    Ltr,
    Rtl,
    #[default]
    Auto,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chunk {
    pub clip_id: Uuid,
    pub part: Part,
    /// The picture's index, for a `picture` part only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<u32>,
    pub seq: u32,
    /// Standard base64, with padding.
    pub data: String,
    pub last: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Part {
    Markdown,
    PictureList,
    Picture,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Commit {
    pub clip_id: Uuid,
    #[serde(default)]
    pub sent: Vec<u32>,
    #[serde(default)]
    pub left_out: Vec<u32>,
    #[serde(default)]
    pub closed_early: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cancel {
    pub clip_id: Uuid,
}

/// One entry of a `picture_list` part (D40).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListedPicture {
    pub index: u32,
    pub url: String,
    pub loaded: bool,
}

// ------------------------------------------------------------- from the helper

/// Every message the helper sends.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FromHelper {
    Ready(Ready),
    Progress(Progress),
    Saved(Saved),
    Cancelled(Cancelled),
    Opened(Acted),
    Undone(Acted),
    Error(ErrorMessage),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceRef {
    pub id: Uuid,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ready {
    pub protocol: u32,
    pub koru_version: String,
    pub state: ReadyState,
    pub koru_store: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<WorkspaceRef>,
    /// How long Koru's answer has been the workspace in front (D14).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settled_for_ms: Option<u64>,
    #[serde(default)]
    pub rechecked: Vec<Rechecked>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadyState {
    Ready,
    NeedsSetup,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rechecked {
    pub clip_id: Uuid,
    pub answer: RecheckAnswer,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<WorkspaceRef>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecheckAnswer {
    Saved,
    Gone,
    Never,
    Absent,
    Elsewhere,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Progress {
    pub clip_id: Uuid,
    pub done: u32,
    pub total: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Saved {
    pub clip_id: Uuid,
    pub workspace: WorkspaceRef,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pictures_kept: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pictures_total: Option<u32>,
    #[serde(default)]
    pub missing: Vec<Missing>,
    /// The result of an earlier try; then there are no counts (D30).
    #[serde(default)]
    pub replayed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Missing {
    pub reason: MissingReason,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MissingReason {
    Pictures,
    Text,
    StillLoading,
    ClosedEarly,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cancelled {
    pub clip_id: Uuid,
    /// Never sent in slice 1 (D22).
    #[serde(default, rename = "final", skip_serializing_if = "Option::is_none")]
    pub is_final: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Acted {
    pub clip_id: Uuid,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorMessage {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip_id: Option<Uuid>,
    pub code: Code,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cause: Option<Cause>,
    /// With `workspace_gone`: the workspace now in front, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub front: Option<WorkspaceRef>,
}

/// The helper answers in codes, never sentences (§6).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Code {
    NeedsSetup,
    KoruUnavailable,
    Refused,
    WorkspaceGone,
    ClipGone,
    WriteFailed,
    /// Koru may have the clip and the helper cannot say: sent and not
    /// answered, or ownership unclear and nothing sent (D35, D43). To an
    /// action: nothing was done.
    Unconfirmed,
    TooLarge,
    OtherStore,
    Protocol,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cause {
    Trash,
    Removed,
    DiskFull,
    ReadOnly,
    Store,
}

impl FromHelper {
    /// `error` with a code and nothing else.
    pub fn error(clip_id: Option<Uuid>, code: Code) -> Self {
        Self::Error(ErrorMessage {
            clip_id,
            code,
            cause: None,
            front: None,
        })
    }
}

/// Decode one message from the extension, and apply the checks that the
/// types alone cannot: the size of `recheck`. Anything refused is
/// [`Code::Protocol`].
pub fn decode_from_extension(body: &[u8]) -> Result<FromExtension, Code> {
    let message: FromExtension = serde_json::from_slice(body).map_err(|_| Code::Protocol)?;
    if let FromExtension::Hello(hello) = &message
        && hello.recheck.len() > MAX_RECHECK
    {
        return Err(Code::Protocol);
    }
    Ok(message)
}

/// Decode one message from the helper. The extension's side of the same
/// rule; used here by the tests that hold both sides to the vectors.
pub fn decode_from_helper(body: &[u8]) -> Result<FromHelper, Code> {
    serde_json::from_slice(body).map_err(|_| Code::Protocol)
}
