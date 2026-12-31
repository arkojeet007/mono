// SPDX-License-Identifier: MPL-2.0

//! Two entries for one page are one page (web clipper D37, D45, D46).
//!
//! There is no mergeable `LoroTree::create`, so two replicas that each make
//! the page for one derived id before they meet leave two tree nodes naming
//! it. Only derived ids can do that: the web clipper's Web clips page and the
//! task pages' documents. The list keeps the lowest tree id as the page's
//! entry (`reindex`); these tests hold the rest of the list to the same
//! answer: one page, with the children of both entries, in every read and
//! every check, after merging in either order, a second delivery, and a
//! reload.
//!
//! A peer id of 1 wins the tie against 2: a `TreeID` orders by peer first.

use super::*;

/// Two replicas of one list that each made Web clips, with its own clip,
/// before they met. Beside them, an ordinary page with a nested child.
struct Split {
    a: Manifest,
    b: Manifest,
    /// The list both started from.
    base: Vec<u8>,
    clips: DocumentId,
    clip_a: DocumentId,
    clip_b: DocumentId,
    /// Under `clip_a`.
    nested: DocumentId,
    page: DocumentId,
    page_child: DocumentId,
    a_wins: bool,
}

impl Split {
    /// The clip under the entry that lost the tie.
    fn losing_clip(&self) -> DocumentId {
        if self.a_wins {
            self.clip_b
        } else {
            self.clip_a
        }
    }

    fn updates(&self) -> (Vec<u8>, Vec<u8>) {
        let base = Manifest::from_snapshot(&self.base).unwrap().version();
        (
            self.a.export_updates_since(&base).unwrap(),
            self.b.export_updates_since(&base).unwrap(),
        )
    }

    /// A third replica that receives both sides, in the order asked, each
    /// delivered twice.
    fn received(&self, a_first: bool) -> Manifest {
        let (from_a, from_b) = self.updates();
        let mut r = Manifest::from_snapshot(&self.base).unwrap();
        r.set_peer_id(3).unwrap();
        let order = if a_first {
            [&from_a, &from_b]
        } else {
            [&from_b, &from_a]
        };
        for _ in 0..2 {
            for frame in order {
                r.import(frame).unwrap();
            }
        }
        r
    }
}

fn split_with(
    a_wins: bool,
    before_sync: impl FnOnce(&mut Manifest, &mut Manifest, DocumentId),
) -> Split {
    let (mut a, mut b) = pair();
    let (pa, pb) = if a_wins { (1, 2) } else { (2, 1) };
    a.set_peer_id(pa).unwrap();
    b.set_peer_id(pb).unwrap();
    let page = DocumentId::new();
    let page_child = DocumentId::new();
    a.add_document(page, "Ordinary", "page", None).unwrap();
    a.add_document(page_child, "Nested ordinary", "page", Some(page))
        .unwrap();
    converge(&mut a, &mut b);
    let base = a.export_snapshot().unwrap();

    let clips = DocumentId::new();
    let (clip_a, clip_b, nested) = (DocumentId::new(), DocumentId::new(), DocumentId::new());
    a.add_document(clips, "Web clips", "page", None).unwrap();
    a.add_document(clip_a, "Clip A", "page", Some(clips))
        .unwrap();
    a.add_document(nested, "Under A", "page", Some(clip_a))
        .unwrap();
    b.add_document(clips, "Web clips", "page", None).unwrap();
    b.add_document(clip_b, "Clip B", "page", Some(clips))
        .unwrap();
    before_sync(&mut a, &mut b, clips);
    Split {
        a,
        b,
        base,
        clips,
        clip_a,
        clip_b,
        nested,
        page,
        page_child,
        a_wins,
    }
}

fn split(a_wins: bool) -> Split {
    split_with(a_wins, |_, _, _| {})
}

fn reloaded(m: &Manifest) -> Manifest {
    Manifest::from_snapshot(&m.export_snapshot().unwrap()).unwrap()
}

fn rows(entries: &[DocumentEntry], id: DocumentId) -> Vec<DocumentEntry> {
    entries.iter().filter(|e| e.id == id).cloned().collect()
}

fn parent(m: &Manifest, id: DocumentId) -> Option<DocumentId> {
    m.entries()
        .into_iter()
        .find(|e| e.id == id)
        .and_then(|e| e.parent)
}

fn sorted(mut entries: Vec<DocumentEntry>) -> Vec<DocumentEntry> {
    entries.sort_by_key(|e| e.id.to_storage());
    entries
}

/// Every replica of every case: the merged result, the two sides after they
/// exchange, and each of those reloaded from a snapshot.
fn every_replica(s: &mut Split) -> Vec<(String, Manifest)> {
    let mut out = Vec::new();
    for a_first in [true, false] {
        let r = s.received(a_first);
        out.push((format!("received, a first: {a_first}"), reloaded(&r)));
        out.push((format!("received, a first: {a_first}, live"), r));
    }
    converge(&mut s.a, &mut s.b);
    out.push(("a".into(), reloaded(&s.a)));
    out.push(("b".into(), reloaded(&s.b)));
    out
}

fn assert_one_web_clips(name: &str, m: &Manifest, s: &Split) {
    let entries = m.entries();
    assert_eq!(
        rows(&entries, s.clips).len(),
        1,
        "{name}: Web clips listed once"
    );
    for clip in [s.clip_a, s.clip_b] {
        let found = rows(&entries, clip);
        assert_eq!(
            found.len(),
            1,
            "{name}: each clip listed once: {entries:#?}"
        );
        assert_eq!(
            found[0].parent,
            Some(s.clips),
            "{name}: each clip under Web clips"
        );
    }
    assert_eq!(
        parent(m, s.nested),
        Some(s.clip_a),
        "{name}: the nested child"
    );
    assert_eq!(
        parent(m, s.page_child),
        Some(s.page),
        "{name}: ordinary pages"
    );

    let (live, trashed) = m.partitioned_entries();
    assert!(trashed.is_empty(), "{name}: nothing is in Trash");
    assert_eq!(
        sorted(live),
        sorted(entries.clone()),
        "{name}: the two listings agree"
    );

    for clip in [s.clip_a, s.clip_b] {
        let entry = m
            .entry(clip)
            .unwrap()
            .unwrap_or_else(|| panic!("{name}: the direct lookup finds each clip"));
        assert_eq!(entry.parent, Some(s.clips), "{name}: the lookup's parent");
    }

    let under: Vec<_> = entries
        .iter()
        .filter(|e| e.parent == Some(s.clips))
        .collect();
    let ordinals: Vec<u32> = under.iter().map(|e| e.ordinal).collect();
    assert!(
        ordinals.windows(2).all(|pair| pair[0] < pair[1]),
        "{name}: sibling ordinals follow the listing and never repeat: {ordinals:?}"
    );
}

/// The case the second review reproduced: each device's clips under one Web
/// clips, wherever they were merged and in whichever order.
#[test]
fn two_web_clips_entries_are_listed_as_one_page_with_both_clips() {
    for a_wins in [true, false] {
        let mut s = split(a_wins);
        for (name, m) in every_replica(&mut s) {
            assert_one_web_clips(&format!("a wins: {a_wins}, {name}"), &m, &s);
        }
    }
}

#[test]
fn trash_and_restore_reach_the_clips_of_both_entries() {
    for a_wins in [true, false] {
        let s = split(a_wins);
        let mut m = s.received(true);
        m.trash_document(s.clips, at(), None).unwrap();
        for id in [s.clip_a, s.clip_b, s.nested] {
            assert!(m.is_trashed(id), "a wins: {a_wins}: {id} follows Web clips");
        }
        let (live, trashed) = m.partitioned_entries();
        for id in [s.clips, s.clip_a, s.clip_b, s.nested] {
            assert!(
                trashed.iter().any(|e| e.id == id),
                "a wins: {a_wins}: {id} in Trash"
            );
            assert!(!live.iter().any(|e| e.id == id));
        }
        m.restore_document(s.clips).unwrap();
        for id in [s.clips, s.clip_a, s.clip_b, s.nested] {
            assert!(!m.is_trashed(id), "a wins: {a_wins}: {id} restored");
        }
    }
}

/// A move through the hidden entry used to empty the listing: Web clips under
/// an ordinary page, then that page under the losing entry's clip, is a cycle
/// once the two entries are one page, and is refused.
#[test]
fn a_move_that_would_put_web_clips_inside_itself_through_the_other_entry_is_refused() {
    for a_wins in [true, false] {
        let s = split(a_wins);
        let mut m = s.received(true);
        m.move_document(s.clips, Some(s.page), 0).unwrap();
        let refused = m
            .move_document(s.page, Some(s.losing_clip()), 0)
            .expect_err("a cycle through the other entry");
        assert_eq!(refused.code(), Code::InvalidRequest);
        assert_eq!(
            parent(&m, s.clips),
            Some(s.page),
            "the first move stays visible"
        );
        assert_eq!(parent(&m, s.page), None);
        assert!(m.entries().iter().any(|e| e.id == s.losing_clip()));
    }
}

/// Two replicas can still make that cycle between them, one move each. Every
/// read walks it with a bound, and nothing is listed twice.
#[test]
fn a_cycle_made_by_two_replicas_through_the_other_entry_is_walked_with_a_bound() {
    for a_wins in [true, false] {
        let s = split(a_wins);
        let mut one = s.received(true);
        let mut two = s.received(false);
        two.set_peer_id(4).unwrap();
        one.move_document(s.clips, Some(s.page), 0).unwrap();
        two.move_document(s.page, Some(s.losing_clip()), 0).unwrap();
        converge(&mut one, &mut two);
        for m in [&one, &two, &reloaded(&one)] {
            let entries = m.entries();
            for e in &entries {
                assert_eq!(rows(&entries, e.id).len(), 1, "listed once");
            }
            let (live, trashed) = m.partitioned_entries();
            assert_eq!(live.len() + trashed.len(), entries.len());
            for id in [s.clips, s.clip_a, s.clip_b, s.page, s.page_child, s.nested] {
                let _ = m.is_trashed(id);
                let _ = m.entry(id);
                let _ = m.ancestors(id);
            }
        }
    }
}

/// A move among Web clips' children speaks one coordinate across both sets.
#[test]
fn sibling_positions_span_the_children_of_both_entries() {
    for a_wins in [true, false] {
        let s = split(a_wins);
        let mut m = s.received(true);
        let order = |m: &Manifest| -> Vec<DocumentId> {
            m.entries()
                .into_iter()
                .filter(|e| e.parent == Some(s.clips))
                .map(|e| e.id)
                .collect()
        };
        let losing = s.losing_clip();
        let winning = if losing == s.clip_a {
            s.clip_b
        } else {
            s.clip_a
        };
        assert_eq!(
            order(&m),
            vec![winning, losing],
            "the winner's children first"
        );
        // Past the end of its own entry's children, into the other's.
        m.move_document(winning, Some(s.clips), 1).unwrap();
        assert_eq!(
            order(&m),
            vec![losing, winning],
            "a wins: {a_wins}: moved last"
        );
        assert_one_web_clips("after moving last", &m, &s);
        m.move_document(winning, Some(s.clips), 0).unwrap();
        assert_eq!(order(&m), vec![winning, losing], "moved back to the front");
        m.move_document(losing, Some(s.clips), 0).unwrap();
        assert_eq!(order(&m), vec![losing, winning]);
        assert_one_web_clips("after moves", &m, &s);
    }
}

/// D46: one side put its Web clips in Trash before the devices first met.
/// The merged page is in Trash with both clips, whichever entry wins, and a
/// restore holds across a second sync.
#[test]
fn web_clips_trashed_on_one_side_before_the_first_sync_is_in_trash_with_both_clips() {
    for a_wins in [true, false] {
        let mut s = split_with(a_wins, |_, b, clips| {
            b.trash_document(clips, at(), Some("b")).unwrap();
        });
        for a_first in [true, false] {
            let m = s.received(a_first);
            for id in [s.clips, s.clip_a, s.clip_b, s.nested] {
                assert!(
                    m.is_trashed(id),
                    "a wins: {a_wins}, a first: {a_first}: {id}"
                );
            }
            let (live, trashed) = m.partitioned_entries();
            assert!(trashed.iter().any(|e| e.id == s.clips));
            assert!(!live.iter().any(|e| e.id == s.clip_a || e.id == s.clip_b));
            let entry = m.entry(s.clips).unwrap().unwrap();
            assert!(entry.trashed_at.is_some(), "the direct lookup agrees");
        }
        converge(&mut s.a, &mut s.b);
        s.a.restore_document(s.clips).unwrap();
        converge(&mut s.a, &mut s.b);
        for m in [&s.a, &s.b, &reloaded(&s.a), &reloaded(&s.b)] {
            for id in [s.clips, s.clip_a, s.clip_b, s.nested] {
                assert!(!m.is_trashed(id), "a wins: {a_wins}: restored and kept");
            }
            assert_eq!(m.partitioned_entries().1.len(), 0);
        }
    }
}

/// Raw removal, apart from removal for good: removing Web clips removes every
/// entry for it and every child of either entry, and nothing comes back.
#[test]
fn removing_web_clips_removes_both_entries_and_every_child_of_either() {
    for a_wins in [true, false] {
        let mut s = split(a_wins);
        converge(&mut s.a, &mut s.b);
        let mut removed = s.a.remove_document(s.clips).unwrap();
        removed.sort_by_key(|id| id.to_storage());
        let mut expected = vec![s.clips, s.clip_a, s.clip_b, s.nested];
        expected.sort_by_key(|id| id.to_storage());
        assert_eq!(removed, expected, "a wins: {a_wins}");
        converge(&mut s.a, &mut s.b);
        for m in [&s.a, &s.b, &reloaded(&s.a), &reloaded(&s.b)] {
            for id in &expected {
                assert!(!m.contains(*id), "a wins: {a_wins}: {id} came back");
                assert!(!m.entries().iter().any(|e| e.id == *id));
            }
            assert!(m.contains(s.page) && m.contains(s.page_child));
        }
    }
}

/// Final review, check 1: a folder that holds only the losing entry of Web
/// clips. Removing the folder used to delete that entry's clip with it, since
/// a removal took the physical subtree. Web clips keeps both clips.
#[test]
fn removing_a_folder_that_holds_only_the_losing_entry_keeps_both_clips() {
    for remover_receives_a_first in [true, false] {
        let folder = DocumentId::new();
        let folder_child = DocumentId::new();
        let (mut a, mut b) = pair();
        a.set_peer_id(1).unwrap();
        b.set_peer_id(2).unwrap();
        a.add_document(folder, "Folder", "folder", None).unwrap();
        a.add_document(folder_child, "In the folder", "page", Some(folder))
            .unwrap();
        converge(&mut a, &mut b);
        let base = a.export_snapshot().unwrap();
        let base_version = a.version();

        let (clips, clip_a, clip_b) = (DocumentId::new(), DocumentId::new(), DocumentId::new());
        a.add_document(clips, "Web clips", "page", None).unwrap();
        a.add_document(clip_a, "Clip A", "page", Some(clips))
            .unwrap();
        b.add_document(clips, "Web clips", "page", None).unwrap();
        b.add_document(clip_b, "Clip B", "page", Some(clips))
            .unwrap();
        b.move_document(clips, Some(folder), 0).unwrap();

        let from_a = a.export_updates_since(&base_version).unwrap();
        let from_b = b.export_updates_since(&base_version).unwrap();
        let mut r = Manifest::from_snapshot(&base).unwrap();
        r.set_peer_id(3).unwrap();
        let order = if remover_receives_a_first {
            [&from_a, &from_b]
        } else {
            [&from_b, &from_a]
        };
        for frame in order {
            r.import(frame).unwrap();
        }
        assert_eq!(
            parent(&r, clips),
            None,
            "the first peer wins: Web clips at the top"
        );

        let mut removed = r.remove_document(folder).unwrap();
        removed.sort_by_key(|id| id.to_storage());
        let mut subtree = vec![folder, folder_child];
        subtree.sort_by_key(|id| id.to_storage());
        assert_eq!(
            removed, subtree,
            "the removal reports the folder's logical subtree"
        );

        // The removal, with both sides, reaches each peer; they then meet.
        let everything = r.export_updates_since(&base_version).unwrap();
        a.import(&everything).unwrap();
        b.import(&everything).unwrap();
        converge(&mut a, &mut b);
        for (name, m) in [
            ("remover", &r),
            ("remover reloaded", &reloaded(&r)),
            ("a", &a),
            ("b", &b),
            ("a reloaded", &reloaded(&a)),
            ("b reloaded", &reloaded(&b)),
        ] {
            let entries = m.entries();
            assert_eq!(rows(&entries, clips).len(), 1, "{name}: Web clips stays");
            for clip in [clip_a, clip_b] {
                assert_eq!(
                    rows(&entries, clip).first().and_then(|e| e.parent),
                    Some(clips),
                    "{name}: {clip} stays under Web clips: {entries:#?}"
                );
            }
            assert!(!m.contains(folder) && !m.contains(folder_child), "{name}");
        }
    }
}
