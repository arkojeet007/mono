// SPDX-License-Identifier: MPL-2.0

//! **What the Launcher outside Koru started**, on its way to a window.
//!
//! The Launcher is drawn by the Agent; documents, chats and terminals live in
//! Koru. So what somebody starts there is said as an intent, numbered by an id
//! the Agent minted, and answered with [`Request::AckLauncherIntent`]
//! (`crate::Request`).
//!
//! **It may carry what somebody wrote** — a question for a chat — which is why
//! it crosses this channel and never a command line, and why [`Debug`] is
//! written by hand below.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// How far an intent got. Two signals, because *it is on screen* and *it is
/// finished* are different moments for a question that was not sent yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AckState {
    /// A window shows it. The Agent stops waiting for one, and keeps its copy
    /// until [`Self::Done`]: a window can still go away before that.
    Received,
    /// Nothing is left to lose: the chat took the message, or somebody closed
    /// the chat without sending it, or the thing is open.
    Done,
}

/// Which workspace an intent is for, as ids in storage-free uuid form, like
/// every other id on this wire.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Place {
    pub profile: String,
    pub workspace: String,
}

/// Which terminal to start.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionKind {
    Shell,
    Agent,
}

/// What was pasted for a chat: a text, or files on this computer. The Agent keeps the
/// picture until the chat is [`AckState::Done`] with it.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attached {
    /// A picture that was on the clipboard, as a PNG file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture: Option<PathBuf>,
    /// Files that were copied, where they are.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<PathBuf>,
    /// A text of more than a line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

/// How many, and never which: a path names its owner.
impl std::fmt::Debug for Attached {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Attached")
            .field("picture", &self.picture.is_some())
            .field("files", &self.files.len())
            .field("text", &self.text.is_some())
            .finish()
    }
}

impl Attached {
    pub fn is_empty(&self) -> bool {
        self.picture.is_none() && self.files.is_empty() && self.text.is_none()
    }
}

/// One thing started in the Launcher.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LauncherIntent {
    /// A document that exists, in a window of its own.
    OpenDocument {
        place: Place,
        document: String,
    },
    /// A blank page. Nothing is stored until somebody types on it.
    NewBlankDocument {
        place: Place,
    },
    /// A task that was just saved, in a window of its own.
    OpenStandaloneTask {
        place: Place,
        document: String,
        node: String,
    },
    /// A chat, with `prompt` in its message box. `auto_send` sends it as soon
    /// as the chat can; when it cannot, the words stay in the box.
    NewChat {
        place: Place,
        prompt: Option<String>,
        auto_send: bool,
        /// What goes with it.
        #[serde(default, skip_serializing_if = "Attached::is_empty")]
        attached: Attached,
    },
    /// The Tasks page, with the caret in its *Add a task* row.
    NewTask {
        place: Place,
    },
    NewCanvas {
        place: Place,
    },
    /// Another window on the workspace, with a New Tab.
    NewWindow {
        place: Place,
    },
    /// The *New bot* page.
    NewBot {
        place: Place,
    },
    OpenBot {
        place: Place,
        bot: String,
        new_window: bool,
    },
    /// A terminal: the one a window would start itself, or the one
    /// `profile_key` names, in `working_dir`. One of those already running in
    /// that folder is shown instead of another.
    OpenSession {
        place: Place,
        session: SessionKind,
        profile_key: Option<String>,
        working_dir: Option<String>,
    },
    /// A page of Settings, by the token `koru-settings-ui` gives it.
    OpenSettings {
        place: Place,
        page: String,
    },
    OpenSocials {
        place: Place,
    },
    /// The list of things to import from.
    OpenImport {
        place: Place,
    },
    OpenWelcome {
        place: Place,
    },
}

impl LauncherIntent {
    pub fn place(&self) -> &Place {
        match self {
            Self::OpenDocument { place, .. }
            | Self::NewBlankDocument { place }
            | Self::OpenStandaloneTask { place, .. }
            | Self::NewChat { place, .. }
            | Self::NewTask { place }
            | Self::NewCanvas { place }
            | Self::NewWindow { place }
            | Self::NewBot { place }
            | Self::OpenBot { place, .. }
            | Self::OpenSession { place, .. }
            | Self::OpenSettings { place, .. }
            | Self::OpenSocials { place }
            | Self::OpenImport { place }
            | Self::OpenWelcome { place } => place,
        }
    }

    /// Whether it opens in a window of its own, so that a main window that is
    /// not on screen stays off it.
    pub fn own_window(&self) -> bool {
        match self {
            Self::OpenDocument { .. }
            | Self::NewBlankDocument { .. }
            | Self::OpenStandaloneTask { .. }
            | Self::NewChat { .. }
            | Self::NewCanvas { .. }
            | Self::NewWindow { .. }
            | Self::OpenSession { .. } => true,
            Self::OpenBot { new_window, .. } => *new_window,
            Self::NewTask { .. }
            | Self::NewBot { .. }
            | Self::OpenSettings { .. }
            | Self::OpenSocials { .. }
            | Self::OpenImport { .. }
            | Self::OpenWelcome { .. } => false,
        }
    }

    /// The wire word, for a log line that names the kind and nothing else.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::OpenDocument { .. } => "open_document",
            Self::NewBlankDocument { .. } => "new_blank_document",
            Self::OpenStandaloneTask { .. } => "open_standalone_task",
            Self::NewChat { .. } => "new_chat",
            Self::NewTask { .. } => "new_task",
            Self::NewCanvas { .. } => "new_canvas",
            Self::NewWindow { .. } => "new_window",
            Self::NewBot { .. } => "new_bot",
            Self::OpenBot { .. } => "open_bot",
            Self::OpenSession { .. } => "open_session",
            Self::OpenSettings { .. } => "open_settings",
            Self::OpenSocials { .. } => "open_socials",
            Self::OpenImport { .. } => "open_import",
            Self::OpenWelcome { .. } => "open_welcome",
        }
    }
}

/// The kind alone. A prompt is authored text and a folder names its owner, and
/// `{:?}` is how either would reach a log.
impl std::fmt::Debug for LauncherIntent {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("LauncherIntent")
            .field("kind", &self.as_str())
            .finish_non_exhaustive()
    }
}
