// SPDX-License-Identifier: MPL-2.0

//! **What was typed into the global Launcher and is not yet where it belongs**:
//! one file for each, in `local/pending-captures/`.
//!
//! The file is written, and on the disk, before the Launcher closes, so from
//! then on nothing that was typed depends on this process, on the Store or on a
//! window staying alive. It goes only once the task is in the Store, or the
//! chat took its words, or somebody threw it away.
//!
//! The files hold what a person wrote. They are never synced, their content is
//! never logged, and the types here print an id and a kind only.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use koru_core::time::{DateOnly, Temporal, TimeZoneName, ZonedDateTime};
use koru_store_core::ids::{DocumentId, ProfileId, WorkspaceId};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// The only format there has been. A file that says anything else was written
/// by another version of Koru: it is left alone.
const SCHEMA_VERSION: u32 = 1;
/// How much one record may hold. Far more than anybody types; a paste of a
/// whole book is refused while the Launcher is still open to say so.
const MAX_BYTES: usize = 1024 * 1024;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Record {
    schema_version: u32,
    pub id: Uuid,
    pub created_at_ms: i64,
    pub profile_id: ProfileId,
    pub workspace_id: WorkspaceId,
    #[serde(flatten)]
    pub what: Captured,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Captured {
    Task(TaskCapture),
    ChatPrompt(ChatPrompt),
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskCapture {
    /// The tasks document it goes into. Written before the task is, so a
    /// second attempt looks for the task in the same one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_id: Option<DocumentId>,
    /// The task's own id, made once: whether the document has it is how an
    /// attempt that was cut short finds out that it had succeeded.
    pub node_id: Uuid,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due: Option<Due>,
    /// The list it goes to. Absent for the Inbox.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub list_id: Option<String>,
}

/// A due date as the person meant it when they wrote it: a timed one keeps the
/// zone this computer was in then.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Due {
    Date { date: String },
    DatetimeZoned { at_ms: i64, zone: String },
}

impl Due {
    pub fn of(when: koru_when::When) -> Option<Self> {
        match koru_time_zone::to_temporal(when.into()) {
            Temporal::Date(day) => Some(Self::Date {
                date: day.to_storage(),
            }),
            Temporal::Zoned(at) => Some(Self::DatetimeZoned {
                at_ms: at.instant_ms(),
                zone: at.zone().as_str().to_owned(),
            }),
            Temporal::Floating(_) => None,
        }
    }

    pub fn temporal(&self) -> Option<Temporal> {
        match self {
            Self::Date { date } => DateOnly::parse(date).map(Temporal::Date),
            Self::DatetimeZoned { at_ms, zone } => TimeZoneName::parse(zone)
                .map(|zone| Temporal::Zoned(ZonedDateTime::new(*at_ms, zone))),
        }
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatPrompt {
    pub prompt: String,
    pub auto_send: bool,
    /// The agent it is for. Absent for the one new chats start with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_key: Option<String>,
    /// A pasted picture goes with it: the file beside this one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub picture: bool,
    /// Copied files that go with it, where they are.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<PathBuf>,
    /// A pasted text that goes with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    pub state: PromptState,
}

/// Where a chat's first words are. `DeliveredToWindow` is only as good as the
/// window's connection, which no file can hold: after a restart it says the
/// words were on a screen, and the window is given a moment to say they are.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PromptState {
    PendingDelivery,
    DeliveredToWindow,
    WaitingInLauncher,
}

impl Record {
    pub fn new(profile_id: ProfileId, workspace_id: WorkspaceId, what: Captured) -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            id: Uuid::new_v4(),
            created_at_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |since| since.as_millis() as i64),
            profile_id,
            workspace_id,
            what,
        }
    }

    pub fn kind(&self) -> &'static str {
        match self.what {
            Captured::Task(_) => "task",
            Captured::ChatPrompt(_) => "chat_prompt",
        }
    }
}

impl std::fmt::Debug for Record {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Record({} {})", self.kind(), self.id)
    }
}

/// The folder. Cheap to clone: the window thread writes new records and the
/// worker removes them, and no two ever write the same one at once.
#[derive(Clone, Debug)]
pub struct Spool {
    folder: PathBuf,
}

impl Spool {
    /// Beside the Store's own folder, with this computer's other local state.
    pub fn beside(store_root: &Path) -> Self {
        Self {
            folder: koru_channel::local_root_beside(store_root).join("pending-captures"),
        }
    }

    fn path(&self, id: Uuid) -> PathBuf {
        self.folder.join(format!("{id}.json"))
    }

    /// Where the picture that goes with `id` is.
    pub fn picture(&self, id: Uuid) -> PathBuf {
        self.folder.join(format!("{id}.png"))
    }

    /// Put the picture for `id` on the disk, before its record: one without a
    /// record is swept away when the Agent starts.
    pub fn write_picture(&self, id: Uuid, png: &[u8]) -> io::Result<()> {
        self.put(id, &self.picture(id), png)
    }

    /// Put `record` on the disk, whole or not at all. An error means nothing
    /// was kept, and whoever asked must keep what was typed.
    pub fn write(&self, record: &Record) -> io::Result<()> {
        let bytes = serde_json::to_vec(record)?;
        if bytes.len() > MAX_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::FileTooLarge,
                "longer than one capture may be",
            ));
        }
        self.put(record.id, &self.path(record.id), &bytes)
    }

    fn put(&self, id: Uuid, path: &Path, bytes: &[u8]) -> io::Result<()> {
        create_private(&self.folder)?;
        let partial = self.folder.join(format!("{id}.tmp"));
        let written = (|| {
            let mut file = std::fs::File::create(&partial)?;
            file.write_all(bytes)?;
            file.sync_all()?;
            drop(file);
            std::fs::rename(&partial, path)
        })();
        if written.is_err() {
            let _ = std::fs::remove_file(&partial);
        }
        written
    }

    /// What `id` held is where it belongs, or nobody wants it.
    pub fn remove(&self, id: Uuid) {
        let _ = std::fs::remove_file(self.picture(id));
        if let Err(error) = std::fs::remove_file(self.path(id))
            && error.kind() != io::ErrorKind::NotFound
        {
            tracing::warn!(%id, %error, "a delivered capture could not be removed");
        }
    }

    /// Everything waiting, oldest first, and the leftovers of writes that were
    /// cut short swept away. Once, as the Agent starts. A file that cannot be
    /// read stays where it is, for a person or a newer Koru to look at.
    pub fn open(&self) -> Vec<Record> {
        let Ok(entries) = std::fs::read_dir(&self.folder) else {
            return Vec::new();
        };
        let mut records = Vec::new();
        let mut pictures = Vec::new();
        for path in entries.flatten().map(|entry| entry.path()) {
            match path.extension().and_then(|end| end.to_str()) {
                Some("tmp") => {
                    let _ = std::fs::remove_file(&path);
                }
                Some("png") => pictures.push(path),
                Some("json") => match read(&path) {
                    Ok(record) => records.push(record),
                    Err(error) => {
                        let name = path.file_name().unwrap_or_default().to_string_lossy();
                        tracing::warn!(file = %name, %error, "a capture could not be read");
                    }
                },
                _ => {}
            }
        }
        for picture in pictures {
            if !picture.with_extension("json").exists() {
                let _ = std::fs::remove_file(&picture);
            }
        }
        records.sort_by_key(|record| (record.created_at_ms, record.id));
        records
    }
}

fn read(path: &Path) -> Result<Record, &'static str> {
    // The reasons say nothing of what the file holds.
    let bytes = std::fs::read(path).map_err(|_| "unreadable")?;
    let record: Record = serde_json::from_slice(&bytes).map_err(|_| "not a capture")?;
    if record.schema_version != SCHEMA_VERSION {
        return Err("written by another version");
    }
    if path.file_stem().and_then(|stem| stem.to_str()) != Some(&record.id.to_string()) {
        return Err("named for another capture");
    }
    Ok(record)
}

/// The folder, for this person only. On Windows the profile folder it is in
/// already is.
fn create_private(folder: &Path) -> io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(folder)
}

#[cfg(test)]
mod tests;
