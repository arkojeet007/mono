// SPDX-License-Identifier: MPL-2.0

//! "Both or neither" (D32): one refusal stores nothing. A Web clips page
//! already listed outside Trash counts as done (D36), and the parent is
//! checked again at the moment of writing, the clip alone included.

use super::*;

fn pair(web_clips: DocumentId, clip: DocumentId) -> Vec<ImportDocument> {
    vec![
        entry(web_clips, "Web clips", None, "web clips"),
        entry(clip, "Clip", Some(web_clips), "clip"),
    ]
}

fn children(list: &Manifest, parent: DocumentId) -> Vec<DocumentId> {
    list.entries()
        .into_iter()
        .filter(|entry| entry.parent == Some(parent))
        .map(|entry| entry.id)
        .collect()
}

#[test]
fn two_first_saves_end_as_two_clips_under_one_web_clips() {
    let mut f = Fixture::new();
    let workspace = f.workspace("W");
    let web_clips = DocumentId::new();
    let (first, second) = (DocumentId::new(), DocumentId::new());

    let (outcomes, _) = f.import(workspace, BatchImportMode::Together, pair(web_clips, first));
    assert_eq!(outcomes, [Ok(web_clips), Ok(first)]);
    // The second save chose to create Web clips too, and was sent once.
    let (outcomes, room) = f.import(
        workspace,
        BatchImportMode::Together,
        pair(web_clips, second),
    );
    assert_eq!(outcomes, [Err(Code::DocumentExists), Ok(second)]);
    assert!(!room.is_empty());

    let list = f.durable_list(workspace);
    assert_eq!(children(&list, web_clips), [first, second]);
    assert_eq!(
        list.entries()
            .iter()
            .filter(|entry| entry.id == web_clips)
            .count(),
        1
    );
    assert_eq!(
        f.text(workspace, web_clips),
        "web clips",
        "left exactly as it is"
    );
}

#[test]
fn a_web_clips_page_renamed_or_moved_still_takes_the_clip_and_one_in_trash_does_not() {
    let mut f = Fixture::new();
    let workspace = f.workspace("W");
    let web_clips = DocumentId::new();
    let (outcomes, _) = f.import(
        workspace,
        BatchImportMode::Together,
        vec![entry(web_clips, "Web clips", None, "web clips")],
    );
    assert_eq!(outcomes, [Ok(web_clips)]);

    f.edit_list(workspace, |list| {
        list.rename_document(web_clips, "Clippings").unwrap()
    });
    let renamed = DocumentId::new();
    let (outcomes, _) = f.import(
        workspace,
        BatchImportMode::Together,
        pair(web_clips, renamed),
    );
    assert_eq!(outcomes, [Err(Code::DocumentExists), Ok(renamed)]);

    let (folder, _) = f
        .store
        .create_document(workspace, "Folder", "page", None, None, when(3))
        .unwrap();
    f.edit_list(workspace, |list| {
        list.move_document(web_clips, Some(folder), 0).unwrap()
    });
    let moved = DocumentId::new();
    let (outcomes, _) = f.import(workspace, BatchImportMode::Together, pair(web_clips, moved));
    assert_eq!(outcomes, [Err(Code::DocumentExists), Ok(moved)]);

    // In Trash through its folder.
    f.store
        .trash_document_entry(workspace, folder, when(4), None)
        .unwrap();
    let before = f.live_list(workspace).version();
    let (pair_clip, alone) = (DocumentId::new(), DocumentId::new());
    let (outcomes, room) = f.import(
        workspace,
        BatchImportMode::Together,
        pair(web_clips, pair_clip),
    );
    assert!(
        outcomes.iter().all(|outcome| outcome.is_err()),
        "{outcomes:?}"
    );
    assert!(room.is_empty());
    let (outcomes, room) = f.import(
        workspace,
        BatchImportMode::Together,
        vec![entry(alone, "Clip", Some(web_clips), "clip")],
    );
    assert_eq!(outcomes, [Err(Code::DocumentNotFound)]);
    assert!(room.is_empty());
    assert_eq!(f.live_list(workspace).version(), before);
    for id in [pair_clip, alone] {
        assert!(f.repo(workspace).document(id).unwrap().is_none());
    }

    // An importer that is not asking for together keeps today's answer: a
    // parent in Trash is still a parent the list holds.
    let note = DocumentId::new();
    let (outcomes, _) = f.import(
        workspace,
        BatchImportMode::EachOnItsOwn,
        vec![entry(note, "Note", Some(web_clips), "note")],
    );
    assert_eq!(outcomes, [Ok(note)]);
}

#[test]
fn a_malformed_entry_refuses_the_whole_request() {
    let mut f = Fixture::new();
    let workspace = f.workspace("W");
    let web_clips = DocumentId::new();
    let clip = DocumentId::new();
    let mut entries = pair(web_clips, clip);
    entries[1].snapshot = Vec::new();

    let (outcomes, room) = f.import(workspace, BatchImportMode::Together, entries);
    assert_eq!(
        outcomes,
        [Err(Code::InvalidRequest), Err(Code::InvalidRequest)]
    );
    assert!(room.is_empty());
    assert!(f.repo(workspace).document(web_clips).unwrap().is_none());
    assert!(!f.durable_list(workspace).contains(web_clips));
}
