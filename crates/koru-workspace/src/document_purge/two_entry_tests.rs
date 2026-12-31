// SPDX-License-Identifier: MPL-2.0

//! The window's removal for good of one page, when that page has two entries
//! in the list (web clipper D37, D45): the children of both are kept,
//! detached to the top level as for any purged parent, and no second entry
//! comes back.

use super::*;
use koru_core::schema::WorkspaceDoc;
use koru_store_core::manifest::Manifest;

#[test]
fn a_purged_page_with_two_entries_keeps_the_children_of_both_and_does_not_come_back() {
    for a_wins in [true, false] {
        let workspace = WorkspaceId::new();
        let mut ws = Workspace::new(WorkspaceDoc::create(workspace, "fixture").unwrap());
        ws.current = Some(workspace);
        let at = koru_store_core::model::Timestamp::from_millis(1);
        let (clips, clip_a, clip_b) = (DocumentId::new(), DocumentId::new(), DocumentId::new());
        let id = explore::store_document;

        let mut a = Manifest::create(explore::store_workspace(workspace), "fixture", at).unwrap();
        let mut b = Manifest::from_snapshot(&a.export_snapshot().unwrap()).unwrap();
        let (pa, pb) = if a_wins { (1, 2) } else { (2, 1) };
        a.set_peer_id(pa).unwrap();
        b.set_peer_id(pb).unwrap();
        for (side, clip) in [(&mut a, clip_a), (&mut b, clip_b)] {
            side.add_document(id(clips), "Web clips", "page", None)
                .unwrap();
            side.add_document(id(clip), "Clip", "page", Some(id(clips)))
                .unwrap();
        }
        a.import(&b.export_all_updates().unwrap()).unwrap();
        ws.manifest = Some(a);

        ws.suppress_purged_document(clips).unwrap();

        let manifest = ws.manifest.as_ref().unwrap();
        let reloaded = Manifest::from_snapshot(&manifest.export_snapshot().unwrap()).unwrap();
        for m in [manifest, &reloaded] {
            assert!(
                !m.contains(id(clips)),
                "a wins: {a_wins}: no second Web clips"
            );
            let entries = m.entries();
            for clip in [clip_a, clip_b] {
                assert_eq!(
                    entries.iter().find(|e| e.id == id(clip)).map(|e| e.parent),
                    Some(None),
                    "a wins: {a_wins}: {clip} kept at the top level"
                );
            }
        }
    }
}

/// Not D37's: an ordinary purged page with one child, which the window
/// detaches the same way.
#[test]
fn a_purged_page_with_one_entry_keeps_its_child() {
    let workspace = WorkspaceId::new();
    let mut ws = Workspace::new(WorkspaceDoc::create(workspace, "fixture").unwrap());
    ws.current = Some(workspace);
    let at = koru_store_core::model::Timestamp::from_millis(1);
    let (page, child) = (DocumentId::new(), DocumentId::new());
    let id = explore::store_document;
    let mut m = Manifest::create(explore::store_workspace(workspace), "fixture", at).unwrap();
    m.add_document(id(page), "Page", "page", None).unwrap();
    m.add_document(id(child), "Child", "page", Some(id(page)))
        .unwrap();
    ws.manifest = Some(m);

    ws.suppress_purged_document(page).unwrap();

    let m = ws.manifest.as_ref().unwrap();
    assert!(!m.contains(id(page)));
    assert_eq!(
        m.entries()
            .iter()
            .find(|e| e.id == id(child))
            .map(|e| e.parent),
        Some(None),
        "the child is kept at the top level"
    );
}
