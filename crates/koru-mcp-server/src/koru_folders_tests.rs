// SPDX-License-Identifier: MPL-2.0

use super::*;
use crate::test_support::MemoryStore;

/// **A workspace's Koru folders are listed, empty ones included.** Before,
/// an agent could only guess at folders from the `parent` of the pages in
/// them: an empty folder was invisible and no folder had a name. `documents`
/// is still pages only, so nothing that read it changes.
#[test]
fn list_documents_names_the_workspace_folders_and_keeps_documents_as_pages() {
    let store = MemoryStore::new();
    let research = store.add_document(koru_core::explore::KIND_FOLDER, "Research", "");
    let empty = store.add_document(koru_core::explore::KIND_FOLDER, "Someday", "");
    let page = store.add_document(koru_core::explore::KIND_DOCUMENT, "Findings", "A line");
    let loose = store.add_document(koru_core::explore::KIND_DOCUMENT, "Inbox", "A line");
    store.add_document(koru_core::explore::KIND_FILE, "scan.pdf", "");
    {
        let mut entries = store.entries.lock().unwrap();
        // A folder inside a folder, and a page inside the first.
        entries.iter_mut().find(|e| e.id == empty).unwrap().parent = Some(research);
        entries.iter_mut().find(|e| e.id == page).unwrap().parent = Some(research);
    }
    let listed = store
        .backend()
        .invoke(
            &RequestContext::local(),
            "list_documents",
            json!({ "workspace_id": store.workspace().to_storage() }),
        )
        .unwrap();
    let ids = |key: &str| {
        listed[key]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["id"].as_str().unwrap().to_owned())
            .collect::<std::collections::BTreeSet<_>>()
    };
    assert_eq!(
        ids("folders"),
        [research, empty].iter().map(|id| id.to_storage()).collect()
    );
    assert_eq!(
        ids("documents"),
        [page, loose].iter().map(|id| id.to_storage()).collect()
    );
    let entry = |key: &str, id: StoreDocumentId| {
        listed[key]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["id"] == id.to_storage())
            .unwrap()
            .clone()
    };
    // A folder is read as a page is: its name, its kind and where it sits.
    assert_eq!(entry("folders", research)["title"], "Research");
    assert_eq!(entry("folders", research)["kind"], "folder");
    assert!(entry("folders", research).get("parent").is_none());
    assert_eq!(entry("folders", empty)["parent"], research.to_storage());
    assert_eq!(entry("documents", page)["parent"], research.to_storage());
    assert!(entry("documents", loose).get("parent").is_none());
}

/// **A file says which folder it is kept in**, as a document does, so the
/// Library's tree is whole from the listings: `parent` is the folder's id,
/// and absent for a file at the top.
#[test]
fn a_file_carries_the_folder_it_is_in() {
    let store = MemoryStore::new();
    let folder = store.add_document(koru_core::explore::KIND_FOLDER, "Scans", "");
    let inside = store.add_file("receipt.png", "image/png");
    let loose = store.add_file("logo.png", "image/png");
    store
        .entries
        .lock()
        .unwrap()
        .iter_mut()
        .find(|entry| entry.id == inside)
        .unwrap()
        .parent = Some(folder);
    let listed = store
        .backend()
        .invoke(
            &RequestContext::local(),
            "list_files",
            json!({ "workspace_id": store.workspace().to_storage() }),
        )
        .unwrap();
    let file = |id: StoreDocumentId| {
        listed["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|file| file["file_id"] == id.to_storage())
            .unwrap()
            .clone()
    };
    assert_eq!(file(inside)["parent"], folder.to_storage());
    assert!(file(loose).get("parent").is_none());
}

/// **A folder is not a document.** It is listed, and its id is refused by
/// the tools that read and change a document's nodes, with words that say
/// what the id is not.
#[test]
fn a_folder_is_refused_where_a_document_is_read_or_edited() {
    let store = MemoryStore::new();
    let folder = store.add_document(koru_core::explore::KIND_FOLDER, "Research", "");
    let backend = store.backend();
    let workspace = store.workspace().to_storage();
    for (tool, arguments) in [
        (
            "read_document",
            json!({ "workspace_id": workspace, "document_id": folder.to_storage() }),
        ),
        (
            "edit_document",
            json!({
                "workspace_id": workspace,
                "document_id": folder.to_storage(),
                "base_revision": "0",
                "operations": [{
                    "op": "insert",
                    "parent_id": folder.to_storage(),
                    "kind": "paragraph",
                    "text": "x"
                }],
            }),
        ),
    ] {
        let refused = backend
            .invoke(&RequestContext::local(), tool, arguments)
            .unwrap_err();
        assert_eq!(
            refused.code, "invalid_request",
            "{tool}: {}",
            refused.message
        );
        assert!(
            refused.message.contains("not a page or a note"),
            "{tool}: {}",
            refused.message
        );
    }
}
