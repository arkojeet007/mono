// SPDX-License-Identifier: MPL-2.0

//! Files on their way into a workspace: where their bytes go, which of them
//! the workspace has already, and how a write waits for a busy Store. The app
//! and the agent both store files, so both use this.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use koru_import::ImportProgress;
use koru_store_core::model::DocumentEntry;

/// Blob destination for document import, backed by one Store
/// workspace. Format crates see only `BlobSink`, never the HTTP client.
pub struct StoreBlobSink {
    pub client: koru_api_client::Client,
    pub workspace: koru_store_core::ids::WorkspaceId,
}

impl StoreBlobSink {
    /// [`put`](koru_import::BlobSink::put), refusing in the Store's own terms.
    pub fn try_put(
        &self,
        bytes: Vec<u8>,
        mime: &str,
        filename: Option<&str>,
    ) -> Result<koru_import::StoredBlob, koru_store_core::errors::Error> {
        let blob = self
            .client
            .put_blob(self.workspace, bytes, mime, filename)?;
        Ok(koru_import::StoredBlob {
            hash: blob.hash.as_str().to_owned(),
            mime: blob.mime,
        })
    }

    /// [`put_from`](koru_import::BlobSink::put_from), the same way.
    pub fn try_put_from(
        &self,
        factory: &(dyn Fn() -> Box<dyn std::io::Read + Send> + Send + Sync),
        mime: &str,
        filename: Option<&str>,
    ) -> Result<koru_import::StoredBlob, koru_store_core::errors::Error> {
        let blob = self
            .client
            .put_blob_from(self.workspace, factory, mime, filename)?;
        Ok(koru_import::StoredBlob {
            hash: blob.hash.as_str().to_owned(),
            mime: blob.mime,
        })
    }
}

impl koru_import::BlobSink for StoreBlobSink {
    fn put(
        &self,
        bytes: Vec<u8>,
        mime: &str,
        filename: Option<&str>,
    ) -> Result<koru_import::StoredBlob, koru_import::ImportError> {
        self.try_put(bytes, mime, filename)
            .map_err(|error| koru_import::ImportError::new(error.to_string()))
    }

    fn put_from(
        &self,
        factory: &(dyn Fn() -> Box<dyn std::io::Read + Send> + Send + Sync),
        mime: &str,
        filename: Option<&str>,
    ) -> Result<koru_import::StoredBlob, koru_import::ImportError> {
        self.try_put_from(factory, mime, filename)
            .map_err(|error| koru_import::ImportError::new(error.to_string()))
    }
}

/// The content address of a file entry's bytes, and the row that holds it.
pub fn snapshot_file_locator(snapshot: &[u8]) -> Option<(String, koru_core::NodeId)> {
    let doc = koru_core::WorkspaceDoc::from_snapshot(snapshot).ok()?;
    let hash = doc.blob_hashes().ok()?.into_iter().next()?;
    let node = doc
        .children(koru_core::schema::Parent::Root)
        .ok()?
        .into_iter()
        .next()?;
    Some((hash, node))
}

/// A file the workspace already has.
#[derive(Clone)]
pub struct KnownFile {
    pub document: koru_core::DocumentId,
    pub node: koru_core::NodeId,
    pub title: String,
}

/// How long one document waits for a Store that is busy before it is given
/// up as failed.
pub const STORE_PATIENCE: Duration = Duration::from_secs(300);

/// Whether a Store refusal says "not now" and nothing about the document.
///
/// The Store's worker takes a bounded queue of commands and refuses a request
/// that arrives while it is full (`gateway_saturated`), and a Store that is
/// restarting or slow does not answer at all. Neither is a verdict on what was
/// sent, so both are worth sending again.
pub fn store_is_busy(error: &koru_store_core::errors::Error) -> bool {
    use koru_store_core::errors::Code;
    match error.code() {
        Code::StoreUnreachable => true,
        Code::Internal => {
            let message = error.to_string();
            message.contains("gateway_saturated") || message.contains("deadline_exceeded")
        }
        _ => false,
    }
}

/// One import write, sent again while the Store is only busy.
///
/// **A busy Store used to cost the document.** A very large import keeps the
/// Store working for an hour, with the window, the indexer and sync asking it
/// things at the same time, and every write the Store refused for a full
/// queue was counted as failed: one customer's 31,000-note import stored a
/// third of its notes. The write now waits, a little longer each time, for up
/// to [`STORE_PATIENCE`]; any other error is returned at once.
///
/// `write` is told whether this is a retry. `None` means the import was
/// cancelled while waiting.
pub fn store_with_patience<T>(
    progress: &dyn ImportProgress,
    mut write: impl FnMut(bool) -> Result<T, koru_store_core::errors::Error>,
) -> Option<Result<T, koru_store_core::errors::Error>> {
    let started = Instant::now();
    let mut wait = Duration::from_millis(50);
    let mut retried = false;
    loop {
        match write(retried) {
            Err(error) if store_is_busy(&error) && started.elapsed() < STORE_PATIENCE => {
                if progress.cancelled() {
                    return None;
                }
                std::thread::sleep(wait);
                wait = (wait * 2).min(Duration::from_secs(5));
                retried = true;
            }
            other => return Some(other),
        }
    }
}

/// Live file entries already using each content-addressed blob. The blob store
/// itself deduplicates bytes, but this index prevents a second visible file row
/// from being created for those same bytes.
pub fn known_workspace_files(
    client: &koru_api_client::Client,
    workspace: koru_store_core::ids::WorkspaceId,
) -> Result<HashMap<String, Vec<KnownFile>>, String> {
    let entries = client.documents(workspace).map_err(|error| {
        format!("could not check whether selected files are already known: {error}")
    })?;
    index(
        entries,
        |_| true,
        |entry| {
            client.snapshot(workspace, entry.id).map_err(|error| {
                format!(
                    "could not check existing file {:?} for duplicates: {error}",
                    entry.title
                )
            })
        },
    )
}

/// [`known_workspace_files`], reading only the entries that go by one of
/// `titles`. Adding one file must not read every file there is.
pub fn known_workspace_files_for_titles(
    client: &koru_api_client::Client,
    workspace: koru_store_core::ids::WorkspaceId,
    titles: &[&str],
) -> Result<HashMap<String, Vec<KnownFile>>, koru_store_core::errors::Error> {
    index(
        client.documents(workspace)?,
        |title| titles.contains(&title),
        |entry| client.snapshot(workspace, entry.id),
    )
}

fn index<E>(
    entries: Vec<DocumentEntry>,
    wanted: impl Fn(&str) -> bool,
    snapshot: impl Fn(&DocumentEntry) -> Result<Vec<u8>, E>,
) -> Result<HashMap<String, Vec<KnownFile>>, E> {
    let mut known: HashMap<String, Vec<KnownFile>> = HashMap::new();
    for entry in entries.into_iter().filter(|entry| {
        entry.kind == koru_core::explore::KIND_FILE
            && entry.trashed_at.is_none()
            && wanted(&entry.title)
    }) {
        let Some((hash, node)) = snapshot_file_locator(&snapshot(&entry)?) else {
            continue;
        };
        known.entry(hash).or_default().push(KnownFile {
            document: koru_core::DocumentId::from_uuid(entry.id.as_uuid()),
            node,
            title: entry.title,
        });
    }
    Ok(known)
}

/// Register file entries whose bytes are stored, in order, and answer which
/// entry stands for each: its own, or the one the workspace had already for
/// the same bytes under the same name. Asking again after a lost answer makes
/// no second one.
pub fn store_imported_files(
    client: &koru_api_client::Client,
    workspace: koru_store_core::ids::WorkspaceId,
    files: &[koru_import::ImportedDocument],
) -> Result<Vec<(koru_core::DocumentId, String)>, koru_store_core::errors::Error> {
    use koru_store_core::errors::Code;
    let titles: Vec<&str> = files.iter().map(|file| file.title.as_str()).collect();
    let mut known = known_workspace_files_for_titles(client, workspace, &titles)?;
    files
        .iter()
        .map(|file| {
            let own = koru_core::DocumentId::from_uuid(file.id.as_uuid());
            let Some((hash, node)) = snapshot_file_locator(&file.snapshot) else {
                return Err(koru_store_core::errors::Error::new(
                    Code::InvalidRequest,
                    "a file entry names no file",
                ));
            };
            if let Some(known) = known_file_for_import(&known, &hash, &file.title, true) {
                return Ok((known.document, file.title.clone()));
            }
            match client.store().import_document_at_with_mime(
                workspace,
                file.id,
                &file.title,
                &file.kind,
                file.mime.as_deref(),
                None,
                file.snapshot.clone(),
            ) {
                Err(error) if error.code != Code::DocumentExists => return Err(error),
                _ => {}
            }
            known.entry(hash).or_default().push(KnownFile {
                document: own,
                node,
                title: file.title.clone(),
            });
            Ok((own, file.title.clone()))
        })
        .collect()
}

/// The file entry to use instead of a new one for the bytes `hash` names.
pub fn known_file_for_import<'a>(
    known: &'a HashMap<String, Vec<KnownFile>>,
    hash: &str,
    title: &str,
    exact_name: bool,
) -> Option<&'a KnownFile> {
    let files = known.get(hash)?;
    if exact_name {
        files.iter().find(|file| file.title == title)
    } else {
        files.first()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A write the Store refuses for a full queue is sent again and stored;
    /// a real refusal is returned at once; a lost answer followed by "it
    /// exists" is the caller's to read as stored.
    #[test]
    fn an_import_write_waits_for_a_busy_store() {
        use koru_store_core::errors::{Code, Error};
        let busy = || {
            Error::new(
                Code::Internal,
                "gateway_saturated: the Store worker queue is saturated",
            )
        };
        assert!(store_is_busy(&busy()));
        assert!(store_is_busy(&Error::new(Code::StoreUnreachable, "gone")));
        assert!(!store_is_busy(&Error::new(Code::Internal, "disk failed")));
        assert!(!store_is_busy(&Error::new(Code::DocumentExists, "exists")));

        let mut calls = Vec::new();
        let stored = store_with_patience(&koru_import::NoProgress, |retried| {
            calls.push(retried);
            if calls.len() < 3 { Err(busy()) } else { Ok(7) }
        });
        assert_eq!(stored.unwrap().unwrap(), 7);
        assert_eq!(calls, [false, true, true]);

        let mut calls = 0;
        let refused = store_with_patience(&koru_import::NoProgress, |_| {
            calls += 1;
            Err::<(), _>(Error::new(Code::DocumentExists, "exists"))
        });
        assert_eq!(refused.unwrap().unwrap_err().code(), Code::DocumentExists);
        assert_eq!(calls, 1);

        struct Cancelled;
        impl koru_import::ImportProgress for Cancelled {
            fn update(&self, _: koru_import::ImportStage, _: usize, _: Option<usize>) {}
            fn cancelled(&self) -> bool {
                true
            }
        }
        assert!(store_with_patience(&Cancelled, |_| Err::<(), _>(busy())).is_none());
    }

    #[test]
    fn file_snapshot_exposes_the_content_address_used_for_deduplication() {
        use koru_core::node::{BlobHash, Node};
        use koru_core::schema::Parent;

        let workspace = koru_core::WorkspaceId::new();
        let mut doc = koru_core::WorkspaceDoc::create(workspace, "same.pdf").unwrap();
        doc.insert(
            Parent::Root,
            Node::file("same.pdf", BlobHash("b3:abc".into()), "application/pdf").unwrap(),
        )
        .unwrap();
        let snapshot = doc.export_snapshot().unwrap();
        assert_eq!(
            snapshot_file_locator(&snapshot).map(|(hash, _)| hash),
            Some("b3:abc".into())
        );
    }

    #[test]
    fn composer_file_import_reuses_only_matching_hash_and_name() {
        let hash = "b3:same".to_owned();
        let first = KnownFile {
            document: koru_core::DocumentId::new(),
            node: koru_core::NodeId::new(),
            title: "first.pdf".into(),
        };
        let second = KnownFile {
            document: koru_core::DocumentId::new(),
            node: koru_core::NodeId::new(),
            title: "second.pdf".into(),
        };
        let known = [(hash.clone(), vec![first.clone(), second.clone()])]
            .into_iter()
            .collect();
        assert_eq!(
            known_file_for_import(&known, &hash, "second.pdf", true).map(|file| file.document),
            Some(second.document)
        );
        assert!(known_file_for_import(&known, &hash, "third.pdf", true).is_none());
        assert_eq!(
            known_file_for_import(&known, &hash, "third.pdf", false).map(|file| file.document),
            Some(first.document)
        );
    }

    /// Pasting one file into a workspace of thousands must not read them all.
    #[test]
    fn only_files_of_the_same_name_are_read() {
        let workspace = koru_core::WorkspaceId::new();
        let entry = |title: &str, hash: &str| {
            let stored = koru_import::StoredBlob {
                hash: hash.into(),
                mime: "application/pdf".into(),
            };
            koru_import_files::file_entry(workspace, title.into(), stored, "".into()).unwrap()
        };
        let files = [
            entry("contract.pdf", "b3:a"),
            entry("other.pdf", "b3:b"),
            entry("contract.pdf", "b3:c"),
        ];
        let listed: Vec<DocumentEntry> = files
            .iter()
            .map(|file| {
                serde_json::from_value(serde_json::json!({
                    "id": file.id,
                    "ordinal": 0,
                    "title": file.title,
                    "kind": file.kind,
                }))
                .unwrap()
            })
            .collect();
        let read = std::cell::RefCell::new(Vec::new());
        let known = index(
            listed,
            |title| title == "contract.pdf",
            |entry| {
                read.borrow_mut().push(entry.id);
                let file = files.iter().find(|file| file.id == entry.id).unwrap();
                Ok::<_, ()>(file.snapshot.clone())
            },
        )
        .unwrap();
        assert_eq!(*read.borrow(), [files[0].id, files[2].id]);
        assert_eq!(known.len(), 2);
    }
}
