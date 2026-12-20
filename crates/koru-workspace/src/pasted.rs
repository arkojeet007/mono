// SPDX-License-Identifier: MPL-2.0

//! **What was pasted into the Launcher, saved**: as files of the workspace, as
//! a new document, or with a new task. The app and the agent both do it, with
//! or without a window open and while the Store is still starting.
//!
//! Every id is chosen before anything is sent and the bytes go by what they
//! are, so asking again after a lost answer makes no second file, document or
//! task.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use koru_core::attributes::Priority;
use koru_core::ids::ListId;
use koru_core::node::BlobHash;
use koru_core::time::Temporal;
use koru_core::{
    Attr, AttrValue, DocRef, Node, NodeId, Parent, Ref, WorkspaceDoc, WorkspaceId as CoreWorkspace,
};
use koru_import::{
    BlobSink as _, IdentityMode, ImportContext, ImportError, ImportOptions, ImportProduct,
    ImportProgress, ImportSource, ImportStage, ImportedDocument, Importer as _, StoredBlob,
};
pub use koru_import::{ImportWarning, ImportWarningCode};
use koru_store_core::errors::{Code, Error};
use koru_store_core::ids::{DocumentId, WorkspaceId};

use crate::file_import::{StoreBlobSink, store_imported_files};
use crate::store::{ClientFactory, StoreSession};
use crate::tasks::{self, PlantedTask};

const RETRY_FIRST: Duration = Duration::from_millis(100);
const RETRY_MOST: Duration = Duration::from_secs(2);
/// How often a written task looks for the Store's answer.
const POLL: Duration = Duration::from_millis(15);

/// What was on the clipboard. An empty text is a page with its title alone.
#[derive(Clone, PartialEq, Eq)]
pub enum Content {
    /// A picture, as PNG, and the name it gets when it becomes a file.
    Picture {
        png: Vec<u8>,
        width: u32,
        height: u32,
        name: String,
    },
    Files(Vec<PathBuf>),
    Text(String),
}

/// What it becomes.
#[derive(Clone, PartialEq)]
pub enum Into {
    /// Files of the workspace. Text has no use for this.
    Files {
        /// Words about them, for the note each file carries, and the row they
        /// become there.
        note: Option<(NodeId, String)>,
    },
    Document {
        id: DocumentId,
        title: String,
    },
    Task {
        id: NodeId,
        title: String,
        due: Option<Temporal>,
        /// `None`, or a list that is gone by now, is the Inbox.
        list: Option<String>,
        priority: Option<Priority>,
    },
}

#[derive(Clone, Default)]
pub struct Saved {
    /// The new document, or the tasks document the task is in.
    pub document: Option<DocumentId>,
    /// The task as it was saved: what an *Undo* hands back to
    /// [`tasks::take_back`].
    pub task: Option<Box<PlantedTask>>,
    /// The list the task went to.
    pub list: Option<String>,
    /// The files of the workspace now, under their names.
    pub files: Vec<(koru_core::DocumentId, String)>,
    /// What could not be stored. The rest was.
    pub refused: Vec<ImportWarning>,
}

/// Names are what somebody wrote, and `{:?}` is how they would reach a log.
impl std::fmt::Debug for Saved {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (files, refused) = (self.files.len(), self.refused.len());
        write!(f, "Saved({files} files, {refused} refused)")
    }
}

pub enum Failure {
    /// Asked to. Something may have been stored all the same.
    Stopped,
    /// None of it can be stored, and why. Nothing was written.
    Refused(Vec<ImportWarning>),
    Failed(Error),
}

impl std::fmt::Debug for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Stopped => f.write_str("Stopped"),
            Self::Refused(all) => write!(f, "Refused({})", all.len()),
            Self::Failed(error) => write!(f, "Failed({:?})", error.code),
        }
    }
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Self::Failed(error)
    }
}

/// Whether asking again would get the same answer.
pub fn is_final(code: Code) -> bool {
    matches!(
        code,
        Code::WorkspaceNotFound
            | Code::InvalidRequest
            | Code::InvalidId
            | Code::PayloadTooLarge
            | Code::SchemaTooNew
            | Code::CorruptState
            | Code::CrdtRejected
    )
}

/// Save it and stay until the Store has it, however long that takes. `stop`
/// ends it between two steps. Never on a thread that answers a person.
pub fn save(
    connect: &ClientFactory,
    workspace: WorkspaceId,
    content: &Content,
    into: &Into,
    stop: &AtomicBool,
) -> Result<Saved, Failure> {
    if let Content::Files(paths) = content {
        let refused: Vec<_> = paths
            .iter()
            .filter_map(|path| koru_import_files::refusal(path))
            .collect();
        if refused.len() == paths.len() {
            return Err(Failure::Refused(refused));
        }
    }
    let mut work = Work {
        connect,
        workspace,
        content,
        stop,
        files: None,
        refused: Vec::new(),
    };
    let mut pause = RETRY_FIRST;
    loop {
        if stop.load(Ordering::Relaxed) {
            return Err(Failure::Stopped);
        }
        match work.attempt(into) {
            Err(Failure::Failed(error)) if !is_final(error.code) => {}
            done => return done,
        }
        std::thread::sleep(pause);
        pause = (pause * 2).min(RETRY_MOST);
    }
}

/// A [`save`] on a thread of its own. Dropping it changes nothing: it goes on
/// to its end.
pub struct Saving {
    stop: Arc<AtomicBool>,
}

impl Saving {
    /// `done` hears once how it ended, unless it was [stopped](Self::stop).
    pub fn start(
        connect: ClientFactory,
        workspace: WorkspaceId,
        content: Content,
        into: Into,
        done: impl FnOnce(Result<Saved, Failure>) + Send + 'static,
    ) -> std::io::Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        std::thread::Builder::new()
            .name("koru-launcher-save".into())
            .spawn(move || {
                match save(&connect, workspace, &content, &into, &stopped) {
                    Err(Failure::Stopped) => {}
                    ended => {
                        // The code alone: the rest may name what was pasted.
                        if let Err(Failure::Failed(error)) = &ended {
                            tracing::warn!(code = ?error.code, "the Launcher could not save");
                        }
                        done(ended);
                    }
                }
            })?;
        Ok(Self { stop })
    }

    /// Send nothing that was not sent yet. A request may be on its way, so
    /// what it carries may be stored all the same.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

struct Work<'a> {
    connect: &'a ClientFactory,
    workspace: WorkspaceId,
    content: &'a Content,
    stop: &'a AtomicBool,
    /// File entries whose bytes are stored, built once and sent again as they
    /// are.
    files: Option<Vec<ImportedDocument>>,
    refused: Vec<ImportWarning>,
}

/// What goes into a document or under a task.
enum Body<'a> {
    Picture(StoredBlob, u32, u32),
    Files(&'a [(koru_core::DocumentId, String)]),
    Text(&'a str),
}

impl Work<'_> {
    fn attempt(&mut self, into: &Into) -> Result<Saved, Failure> {
        let client = (self.connect)()?;
        let mut saved = Saved::default();
        let body = match self.content {
            Content::Text(text) => Body::Text(text),
            Content::Picture {
                png, width, height, ..
            } if !matches!(into, Into::Files { .. }) => {
                let blob = client.put_blob(self.workspace, png.clone(), "image/png", None)?;
                let stored = StoredBlob {
                    hash: blob.hash.as_str().to_owned(),
                    mime: blob.mime,
                };
                Body::Picture(stored, *width, *height)
            }
            _ => {
                if self.files.is_none() {
                    self.files = Some(self.build_files(&client)?);
                }
                let files = self.files.as_deref().unwrap_or_default();
                saved.files = store_imported_files(&client, self.workspace, files)?;
                Body::Files(&saved.files)
            }
        };
        if self.stop.load(Ordering::Relaxed) {
            return Err(Failure::Stopped);
        }
        match into {
            Into::Files { note: None } => {}
            Into::Files {
                note: Some((row, words)),
            } => {
                for (file, name) in &saved.files {
                    self.note_on(&client, *file, name, *row, words)?;
                }
            }
            Into::Document { id, title } => {
                self.make_document(&client, *id, title, &body)?;
                saved.document = Some(*id);
            }
            Into::Task { list, .. } => {
                let lists = client.store().task_lists(self.workspace)?;
                let list = list
                    .as_ref()
                    .filter(|id| lists.iter().any(|known| known.id == **id))
                    .cloned();
                let (document, task) = self.make_task(&client, into, list.as_deref(), &body)?;
                saved.document = Some(document);
                saved.task = Some(Box::new(task));
                saved.list = list;
            }
        }
        saved.refused = std::mem::take(&mut self.refused);
        Ok(saved)
    }

    /// Store the bytes and describe the files. Nothing is listed yet.
    fn build_files(
        &mut self,
        client: &koru_api_client::Client,
    ) -> Result<Vec<ImportedDocument>, Failure> {
        let sink = Sink {
            store: StoreBlobSink {
                client: client.clone(),
                workspace: self.workspace,
            },
            trouble: Mutex::new(None),
        };
        let workspace = CoreWorkspace::from_uuid(self.workspace.as_uuid());
        let paths = match self.content {
            Content::Files(paths) => paths.clone(),
            Content::Picture { png, name, .. } => {
                let built = sink
                    .put(png.clone(), "image/png", Some(name))
                    .and_then(|blob| {
                        koru_import_files::file_entry(workspace, name.clone(), blob, name.into())
                    });
                return match built {
                    Ok(file) => Ok(vec![file]),
                    Err(error) => Err(sink.failure(&error).into()),
                };
            }
            Content::Text(_) => {
                return Err(Error::new(Code::InvalidRequest, "text is not a file").into());
            }
        };
        let progress = Progress(self.stop);
        let built = koru_import_files::FileImporter
            .inspect(ImportSource::Files(paths), &progress)
            .and_then(|prepared| {
                prepared.build(
                    ImportOptions {
                        identity: IdentityMode::Copy,
                        accept_warnings: true,
                    },
                    &ImportContext {
                        target_profile: None,
                        target_workspace: Some(self.workspace),
                        occupied_titles: &std::collections::BTreeSet::new(),
                        blobs: &sink,
                        tags: &koru_import::NoTagSink,
                    },
                    &progress,
                )
            });
        if self.stop.load(Ordering::Relaxed) {
            return Err(Failure::Stopped);
        }
        // The Store not taking one of them says nothing about that file: it is
        // all tried again, and the bytes it has already cost nothing.
        if let Some(error) = sink.trouble() {
            return Err(error.into());
        }
        match built {
            Ok(ImportProduct::Documents(content)) => {
                self.refused = content.warnings;
                Ok(content.documents)
            }
            Ok(_) => Err(Error::new(Code::InvalidRequest, "files became a workspace").into()),
            // Read a moment ago and gone now.
            Err(_) => {
                let Content::Files(paths) = self.content else {
                    unreachable!("a picture was answered above");
                };
                let refused = paths
                    .iter()
                    .filter_map(|path| koru_import_files::refusal(path))
                    .collect();
                Err(Failure::Refused(refused))
            }
        }
    }

    fn make_document(
        &self,
        client: &koru_api_client::Client,
        id: DocumentId,
        title: &str,
        body: &Body<'_>,
    ) -> Result<(), Error> {
        let workspace = CoreWorkspace::from_uuid(self.workspace.as_uuid());
        let mut doc = WorkspaceDoc::create(workspace, title).map_err(tasks::internal)?;
        let root = doc
            .insert(Parent::Root, Node::document(title).map_err(shape)?)
            .map_err(tasks::internal)?;
        write_body(&mut doc, root, title, body)?;
        if !matches!(body, Body::Text(text) if !text.is_empty()) {
            // A row to go on writing in.
            doc.insert(Parent::Node(root), Node::paragraph("").map_err(shape)?)
                .map_err(tasks::internal)?;
        }
        doc.stamp_schema_version().map_err(tasks::internal)?;
        let content = doc.export_snapshot().map_err(tasks::internal)?;
        match client.store().import_document_at(
            self.workspace,
            id,
            title,
            koru_core::explore::KIND_DOCUMENT,
            None,
            content,
        ) {
            Err(error) if error.code != Code::DocumentExists => Err(error),
            _ => Ok(()),
        }
    }

    /// The task and what is under it go out as one batch, so nobody sees one
    /// without the other.
    fn make_task(
        &self,
        client: &koru_api_client::Client,
        task: &Into,
        list: Option<&str>,
        body: &Body<'_>,
    ) -> Result<(DocumentId, PlantedTask), Failure> {
        let Into::Task {
            id,
            title,
            due,
            priority,
            ..
        } = task
        else {
            return Err(Error::new(Code::InvalidRequest, "not a task").into());
        };
        let document = match tasks::find_task_list(client, self.workspace, None)? {
            Some(document) => document,
            None => tasks::create_seeded_task_list(client, self.workspace, DocumentId::new())?,
        };
        let (mut session, snapshot) =
            StoreSession::join_with_client_factory(self.connect.clone(), self.workspace, document)?;
        let mut doc = WorkspaceDoc::from_snapshot(&snapshot).map_err(tasks::internal)?;
        let workspace = CoreWorkspace::from_uuid(self.workspace.as_uuid());
        doc.stamp_workspace_id(workspace).map_err(tasks::internal)?;
        tasks::seed_task_list(&mut doc)?;
        if doc.read(*id).is_err() {
            let list = list.and_then(ListId::parse);
            tasks::plant_native_task_with_id(
                &mut doc,
                *id,
                title,
                due.clone(),
                list,
                *priority,
                None,
            )?;
            write_body(&mut doc, *id, title, body)?;
            self.until_durable(&mut session, &mut doc)?;
        }
        session.leave();
        let planted = PlantedTask::read(&doc, *id).map_err(tasks::internal)?;
        Ok((document, planted))
    }

    /// Add `words` to the note `file` carries, which goes by the file's name.
    fn note_on(
        &self,
        client: &koru_api_client::Client,
        file: koru_core::DocumentId,
        name: &str,
        row: NodeId,
        words: &str,
    ) -> Result<(), Failure> {
        let file = DocumentId::from_uuid(file.as_uuid());
        let note = client.store().ensure_file_note(self.workspace, file)?.id;
        let (mut session, snapshot) =
            StoreSession::join_with_client_factory(self.connect.clone(), self.workspace, note)?;
        let mut doc = WorkspaceDoc::from_snapshot(&snapshot).map_err(tasks::internal)?;
        let workspace = CoreWorkspace::from_uuid(self.workspace.as_uuid());
        doc.stamp_workspace_id(workspace).map_err(tasks::internal)?;
        if doc.read(row).is_err() {
            let root = match crate::document_root(&doc) {
                Some(root) => root,
                None => {
                    doc.stamp_schema_version().map_err(tasks::internal)?;
                    doc.insert(Parent::Root, Node::document(name).map_err(shape)?)
                        .map_err(tasks::internal)?
                }
            };
            let said = Node::paragraph(words).map_err(shape)?.with_id(row);
            doc.insert(Parent::Node(root), said)
                .map_err(tasks::internal)?;
            self.until_durable(&mut session, &mut doc)?;
        }
        session.leave();
        Ok(())
    }

    /// Stay until the Store has what `doc` holds on its disk.
    fn until_durable(
        &self,
        session: &mut StoreSession,
        doc: &mut WorkspaceDoc,
    ) -> Result<(), Failure> {
        loop {
            // An error here is the connection's: the session sends the very
            // same operations again once it is back.
            let _ = session.publish(doc);
            let _ = session.drain(doc);
            if !session.owes(doc) {
                return Ok(());
            }
            if let Some(why) = session.stopped() {
                return Err(Error::new(Code::StorageFailed, why.to_owned()).into());
            }
            if self.stop.load(Ordering::Relaxed) {
                return Err(Failure::Stopped);
            }
            std::thread::sleep(POLL);
        }
    }
}

/// Write what was pasted at the end of `parent`, which is called `title`.
fn write_body(
    doc: &mut WorkspaceDoc,
    parent: NodeId,
    title: &str,
    body: &Body<'_>,
) -> Result<(), Error> {
    match body {
        Body::Picture(stored, width, height) => {
            let hash = BlobHash(stored.hash.clone());
            let picture = Node::image(hash, &stored.mime, Some(*width), Some(*height));
            doc.insert(Parent::Node(parent), picture.map_err(shape)?)
                .map_err(tasks::internal)?;
        }
        Body::Files(files) => {
            for (file, name) in *files {
                let row = doc
                    .insert(Parent::Node(parent), Node::paragraph("").map_err(shape)?)
                    .map_err(tasks::internal)?;
                doc.insert_pill(row, 0, &attachment(*file, name))
                    .map_err(tasks::internal)?;
            }
        }
        Body::Text("") => {}
        Body::Text(text) => {
            koru_import_markdown::insert_pasted(doc, parent, without_title(text, title))
                .map_err(|error| Error::new(Code::InvalidRequest, error.to_string()))?;
        }
    }
    Ok(())
}

/// The pill that stands for a stored file in a row.
pub fn attachment(file: koru_core::DocumentId, name: &str) -> Attr {
    Attr::labelled(
        "attachment",
        AttrValue::Ref(Ref::in_doc(
            NodeId::from_uuid(file.as_uuid()),
            DocRef::Document(file),
        )),
        name,
    )
}

/// `text` without its first line, when that line is what the thing is called.
fn without_title<'a>(text: &'a str, title: &str) -> &'a str {
    let text = text.trim_start();
    let (line, rest) = text.split_once('\n').unwrap_or((text, ""));
    let line = line.trim();
    if line == title || line.trim_start_matches('#').trim() == title {
        rest.trim_start_matches(['\r', '\n'])
    } else {
        text
    }
}

/// The Store's blobs, remembering in its own terms why one was not taken.
struct Sink {
    store: StoreBlobSink,
    trouble: Mutex<Option<Error>>,
}

impl Sink {
    fn trouble(&self) -> Option<Error> {
        self.trouble
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
    }

    fn failure(&self, error: &ImportError) -> Error {
        self.trouble()
            .unwrap_or_else(|| Error::new(Code::InvalidRequest, error.to_string()))
    }

    fn keep(&self, error: Error) -> ImportError {
        let said = ImportError::new(error.to_string());
        *self.trouble.lock().unwrap_or_else(|e| e.into_inner()) = Some(error);
        said
    }
}

impl koru_import::BlobSink for Sink {
    fn put(
        &self,
        bytes: Vec<u8>,
        mime: &str,
        filename: Option<&str>,
    ) -> Result<StoredBlob, ImportError> {
        self.store
            .try_put(bytes, mime, filename)
            .map_err(|error| self.keep(error))
    }

    fn put_from(
        &self,
        factory: &(dyn Fn() -> Box<dyn std::io::Read + Send> + Send + Sync),
        mime: &str,
        filename: Option<&str>,
    ) -> Result<StoredBlob, ImportError> {
        self.store
            .try_put_from(factory, mime, filename)
            .map_err(|error| self.keep(error))
    }
}

struct Progress<'a>(&'a AtomicBool);

impl ImportProgress for Progress<'_> {
    fn update(&self, _: ImportStage, _: usize, _: Option<usize>) {}

    fn cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

fn shape(error: koru_core::ShapeError) -> Error {
    Error::new(Code::InvalidRequest, error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_that_became_the_title_is_not_said_twice() {
        let text = "# Plan\r\n\r\nfirst\nsecond";
        assert_eq!(without_title(text, "Plan"), "first\nsecond");
        assert_eq!(without_title(text, "Something else"), text);
        assert_eq!(without_title("only", "only"), "");
    }
}
