// SPDX-License-Identifier: MPL-2.0

//! **What bounds D45 for ordinary pages** (web clipper PLAN.final.md,
//! Increment 3 step 3): on lists with no duplicate id, the changed list code
//! gives exactly the answers today's did, kept as the oracle in `oracle.rs`.
//!
//! Each list is driven by a seeded generator through random adds, moves
//! (including refused ones: into itself, under a descendant, past the end,
//! of an id it no longer holds), renames, Trash, restores, removals and
//! reloads. After every operation both must agree on the operation's own
//! answer, both listings, every id's Trash, ancestors, direct lookup and
//! removal set. A list with one replica never holds a duplicate, so this is
//! the case the change must leave alone.

use super::oracle::Oracle;
use super::*;

const LISTS: u64 = 400;
const OPERATIONS: usize = 120;

/// xorshift64*: deterministic, and no dependency.
struct Generator(u64);

impl Generator {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn pick(&mut self, ids: &[DocumentId]) -> Option<DocumentId> {
        (!ids.is_empty()).then(|| ids[self.below(ids.len())])
    }

    /// An existing id, or now and then none (the top level).
    fn parent(&mut self, ids: &[DocumentId]) -> Option<DocumentId> {
        if self.below(4) == 0 {
            None
        } else {
            self.pick(ids)
        }
    }
}

fn code<T>(result: &Result<T>) -> std::result::Result<(), Code> {
    result.as_ref().map(|_| ()).map_err(|error| error.code())
}

fn lookup(entry: Result<Option<EntryMetadata>>) -> std::result::Result<Option<String>, Code> {
    entry
        .map(|found| {
            found.map(|e| {
                format!(
                    "{:?} {:?} {} {} {:?} {:?} {:?} {:?}",
                    e.id, e.parent, e.title, e.kind, e.mime, e.note, e.trashed_at, e.trashed_by
                )
            })
        })
        .map_err(|error| error.code())
}

fn agree(new: &Manifest, old: &Oracle, ids: &[DocumentId], context: &str) {
    assert_eq!(new.entries(), old.entries(), "{context}: the listing");
    assert_eq!(
        new.partitioned_entries(),
        old.partitioned_entries(),
        "{context}: live and Trash"
    );
    for &id in ids {
        assert_eq!(new.contains(id), old.contains(id), "{context}: holds {id}");
        assert_eq!(
            new.is_trashed(id),
            old.is_trashed(id),
            "{context}: Trash of {id}"
        );
        assert_eq!(
            lookup(new.entry(id)),
            lookup(old.entry(id)),
            "{context}: lookup of {id}"
        );
        if new.contains(id) {
            assert_eq!(
                new.ancestors(id).unwrap(),
                old.ancestors(id).unwrap(),
                "{context}: ancestors of {id}"
            );
            assert_eq!(
                new.subtree_of(id).unwrap(),
                old.subtree_of(id).unwrap(),
                "{context}: what removing {id} takes"
            );
        }
    }
}

#[test]
fn on_lists_with_no_duplicate_the_changed_list_answers_as_todays_did() {
    let mut operations = 0;
    let mut refused = 0;
    for list in 1..=LISTS {
        let mut generator = Generator(list.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let snapshot = fresh().export_snapshot().unwrap();
        let mut peer = 10;
        let mut new = Manifest::from_snapshot(&snapshot).unwrap();
        new.set_peer_id(peer).unwrap();
        let mut old = Oracle::from_snapshot(&snapshot, peer);
        let mut ids: Vec<DocumentId> = Vec::new();
        for step in 0..OPERATIONS {
            let context = format!("list {list}, step {step}");
            let when = Timestamp::from_millis(1_770_000_000_000 + step as i64);
            let ok = match generator.below(20) {
                0..=5 => {
                    let id = DocumentId::new();
                    let parent = generator.parent(&ids);
                    let index = (generator.below(3) > 0).then(|| generator.below(6));
                    let kind = ["page", "folder", "file"][generator.below(3)];
                    let title = format!("{kind} {step}");
                    let a = new.add_document_at(id, &title, kind, parent, index);
                    let b = old.add_document_at_with_mime_and_trash(
                        id, &title, kind, None, parent, index, None,
                    );
                    assert_eq!(code(&a), code(&b), "{context}: add");
                    if a.is_ok() {
                        ids.push(id);
                    }
                    a.is_ok()
                }
                6..=9 => {
                    let id = generator.pick(&ids).unwrap_or_default();
                    let parent = generator.parent(&ids);
                    let index = generator.below(7);
                    let a = new.move_document(id, parent, index);
                    let b = old.move_document(id, parent, index);
                    assert_eq!(code(&a), code(&b), "{context}: move");
                    a.is_ok()
                }
                10..=11 => {
                    let id = generator.pick(&ids).unwrap_or_default();
                    let title = format!("renamed {step}");
                    let a = new.rename_document(id, &title);
                    let b = old.rename_document(id, &title);
                    assert_eq!(code(&a), code(&b), "{context}: rename");
                    a.is_ok()
                }
                12..=13 => {
                    let id = generator.pick(&ids).unwrap_or_default();
                    let a = new.trash_document(id, when, Some("someone"));
                    let b = old.trash_document(id, when, Some("someone"));
                    assert_eq!(code(&a), code(&b), "{context}: trash");
                    a.is_ok()
                }
                14..=15 => {
                    let id = generator.pick(&ids).unwrap_or_default();
                    let a = new.restore_document(id);
                    let b = old.restore_document(id);
                    assert_eq!(code(&a), code(&b), "{context}: restore");
                    a.is_ok()
                }
                16..=17 => {
                    let id = generator.pick(&ids).unwrap_or_default();
                    let a = new.remove_document(id);
                    let b = old.remove_document(id);
                    assert_eq!(
                        a.as_ref().map_err(|e| e.code()),
                        b.as_ref().map_err(|e| e.code()),
                        "{context}: what a removal takes"
                    );
                    a.is_ok()
                }
                _ => {
                    peer += 1;
                    new = Manifest::from_snapshot(&new.export_snapshot().unwrap()).unwrap();
                    new.set_peer_id(peer).unwrap();
                    old = Oracle::from_snapshot(&old.export_snapshot(), peer);
                    true
                }
            };
            operations += 1;
            if !ok {
                refused += 1;
            }
            agree(&new, &old, &ids, &context);
        }
    }
    println!(
        "{LISTS} lists, {operations} operations, {refused} of them refused by both, \
         every answer the same"
    );
    assert_eq!(operations, LISTS as usize * OPERATIONS);
    assert!(refused > 0, "the refusals were exercised");
}
