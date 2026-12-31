// SPDX-License-Identifier: MPL-2.0

//! Web clips with two entries in a Store's list (D37, D45, D46), as two first
//! saves made offline on two devices leave it: the direct lookup, the Store's
//! purge, and the parent check of a "both or neither" publication.

use super::*;

/// A peer id below any the Store draws, so the peer's entry wins the tie, or
/// above, so it loses.
const WINS: u64 = 1;
const LOSES: u64 = u64::MAX - 1;

struct Two {
    workspace: WorkspaceId,
    clips: DocumentId,
    /// The clip saved here, under the Store's own entry.
    here: DocumentId,
    /// The clip saved on the other device, under the other entry.
    there: DocumentId,
}

/// Web clips saved here with one clip; the other device's Web clips, with
/// its own clip, arriving afterwards and written. `there` is stored before
/// either, so its body is here; only its place in the list arrives.
fn two_entries(f: &mut Fixture, peer: u64, trashed_there: bool) -> Two {
    let workspace = f.workspace("Clips");
    let (clips, here, there) = (DocumentId::new(), DocumentId::new(), DocumentId::new());
    let (stored, _) = f.import(
        workspace,
        BatchImportMode::EachOnItsOwn,
        vec![entry(there, "Clip there", None, "there")],
    );
    assert_eq!(stored, vec![Ok(there)]);
    let base = f.live_list(workspace).export_snapshot().unwrap();
    let (stored, _) = f.import(
        workspace,
        BatchImportMode::EachOnItsOwn,
        vec![
            entry(clips, "Web clips", None, ""),
            entry(here, "Clip here", Some(clips), "here"),
        ],
    );
    assert_eq!(stored, vec![Ok(clips), Ok(here)]);

    let mut other = Manifest::from_snapshot(&base).unwrap();
    other.set_peer_id(peer).unwrap();
    let before = other.version();
    other
        .add_document(clips, "Web clips", "page", None)
        .unwrap();
    other.move_document(there, Some(clips), 0).unwrap();
    if trashed_there {
        other.trash_document(clips, when(3), Some("other")).unwrap();
    }
    let list = f.store.manifest_id(workspace).unwrap();
    f.store
        .apply_update(
            workspace,
            list,
            other.export_updates_since(&before).unwrap(),
            when(3),
            UpdateOrigin::Store,
        )
        .unwrap();
    f.store.flush(workspace, list, when(3)).unwrap();
    Two {
        workspace,
        clips,
        here,
        there,
    }
}

#[test]
fn each_clip_of_a_web_clips_with_two_entries_is_found_and_listed() {
    for peer in [WINS, LOSES] {
        let mut f = Fixture::new();
        let t = two_entries(&mut f, peer, false);
        for clip in [t.here, t.there] {
            let live = f
                .store
                .document_entry_live(t.workspace, clip)
                .unwrap()
                .unwrap_or_else(|| panic!("peer {peer}: the direct lookup finds {clip}"));
            assert_eq!(live.parent, Some(t.clips));
            let listed: Vec<_> = f
                .store
                .documents(t.workspace)
                .unwrap()
                .into_iter()
                .filter(|e| e.id == clip)
                .collect();
            assert_eq!(listed.len(), 1, "peer {peer}: the listing has {clip} once");
            assert_eq!(listed[0].parent, Some(t.clips));
        }
        let clips: Vec<_> = f
            .store
            .documents(t.workspace)
            .unwrap()
            .into_iter()
            .filter(|e| e.id == t.clips)
            .collect();
        assert_eq!(clips.len(), 1, "Web clips listed once");
    }
}

/// Removal for good, apart from raw removal: purging only Web clips keeps
/// both clips, detached to the top level as any purge detaches children, and
/// no second Web clips comes back. D37 never makes a child purged: neither
/// clip has evidence of its own, and both keep their bodies and locations.
#[test]
fn purging_web_clips_keeps_the_clips_of_both_entries_and_brings_no_second_one_back() {
    for peer in [WINS, LOSES] {
        let mut f = Fixture::new();
        let t = two_entries(&mut f, peer, false);
        let system = loro::LoroDoc::new();
        system.get_map("meta").insert("schema", 1).unwrap();
        system
            .get_map("pages")
            .ensure_mergeable_map("purged")
            .unwrap()
            .ensure_mergeable_map(&t.clips.to_storage())
            .unwrap()
            .insert("event", "retained evidence")
            .unwrap();
        system.commit();
        f.store
            .import_document(
                t.workspace,
                "",
                "koru-system",
                None,
                system.export(loro::ExportMode::snapshot()).unwrap(),
                when(4),
            )
            .unwrap();
        f.store
            .freeze_document_purge(t.workspace, t.clips, when(5))
            .unwrap();
        let expected = f.store.version(t.workspace, t.clips).unwrap();
        assert!(
            f.store
                .release_document_purge(t.workspace, t.clips, &expected, None, when(6))
                .unwrap()
        );
        for reopened in [false, true] {
            if reopened {
                f.reopen();
            }
            let listed = f.store.documents(t.workspace).unwrap();
            assert!(
                !listed.iter().any(|e| e.id == t.clips),
                "peer {peer}, reopened {reopened}: no second Web clips came back"
            );
            assert!(!f.live_list(t.workspace).contains(t.clips));
            for clip in [t.here, t.there] {
                let row = listed.iter().find(|e| e.id == clip);
                assert_eq!(
                    row.map(|e| e.parent),
                    Some(None),
                    "peer {peer}, reopened {reopened}: {clip} detached to the top"
                );
                assert_eq!(f.store.locate(clip).unwrap(), Some(t.workspace));
                assert!(f.store.snapshot(t.workspace, clip).is_ok());
            }
        }
    }
}

/// Increment 2's parent check reads the logical parent and its Trash: Web
/// clips is in Trash when either entry is (D46), and a clip published under
/// it alone is refused whole; when neither is, the clip is listed under it.
#[test]
fn a_clip_published_under_web_clips_reads_the_trash_of_both_entries() {
    for peer in [WINS, LOSES] {
        for trashed_there in [false, true] {
            let mut f = Fixture::new();
            let t = two_entries(&mut f, peer, trashed_there);
            let clip = DocumentId::new();
            let (answers, _) = f.import(
                t.workspace,
                BatchImportMode::Together,
                vec![entry(clip, "New clip", Some(t.clips), "new")],
            );
            if trashed_there {
                assert_eq!(
                    answers,
                    vec![Err(Code::DocumentNotFound)],
                    "peer {peer}: Web clips is in Trash through the other entry"
                );
                assert!(!f.live_list(t.workspace).contains(clip));
            } else {
                assert_eq!(answers, vec![Ok(clip)], "peer {peer}");
                let live = f.store.document_entry_live(t.workspace, clip).unwrap();
                assert_eq!(live.map(|e| e.parent), Some(Some(t.clips)));
            }
        }
    }
}
