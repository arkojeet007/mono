// SPDX-License-Identifier: MPL-2.0

//! **The generation search** (TECHNICAL §7, PLAN Increment 5): which Web
//! clips a clip goes under, against the Store fake. Every case is checked
//! twice: the generation found, and what the publication sent for it.

use std::time::Instant;

use koru_core::ids::{DocumentId, WorkspaceId, web_clips_document_id};

use super::capture;
use super::fake::{FakeStore, State};
use crate::assembly::Capture;
use crate::contract::Code;
use crate::lookup::{Lookup, NotAFact};
use crate::publish::{self, Generation, Outcome, STORE_CALL};

fn a_capture() -> Capture {
    capture("Words.\n", &[], 0)
}

fn web_clips(workspace: WorkspaceId, generation: u64) -> DocumentId {
    web_clips_document_id(workspace, generation)
}

fn one_workspace() -> (FakeStore, WorkspaceId) {
    let workspace = WorkspaceId::new();
    (
        FakeStore::new(State::with_workspaces(&[workspace])),
        workspace,
    )
}

fn search(store: &FakeStore, workspace: WorkspaceId) -> Result<Generation, NotAFact> {
    let lists = Lookup::new(store, Instant::now() + STORE_CALL);
    publish::generation(&lists, workspace)
}

/// Each request sent: every entry's id and parent, in order.
type Sent = Vec<Vec<(DocumentId, Option<DocumentId>)>>;

/// Publish one clip, and answer what was sent.
fn save(store: &FakeStore, workspace: WorkspaceId) -> (Outcome, Sent) {
    store.sent.borrow_mut().clear();
    let lists = Lookup::new(store, Instant::now() + STORE_CALL);
    let outcome = publish::publish(store, store, &lists, workspace, &a_capture(), "Web clips");
    let sent = store
        .sent
        .borrow()
        .iter()
        .map(|(_, entries)| {
            entries
                .iter()
                .map(|entry| (entry.page.id, entry.parent))
                .collect()
        })
        .collect();
    (outcome, sent)
}

/// A new Web clips at `generation`, sent with the clip under it.
fn created_at(sent: &Sent, workspace: WorkspaceId, generation: u64) -> bool {
    let id = web_clips(workspace, generation);
    sent.len() == 1 && sent[0].len() == 2 && sent[0][0] == (id, None) && sent[0][1].1 == Some(id)
}

fn unconfirmed() -> Outcome {
    Outcome::Failed {
        code: Code::Unconfirmed,
        cause: None,
    }
}

#[test]
fn a_workspace_that_never_had_a_clip_creates_generation_zero() {
    let (store, workspace) = one_workspace();
    assert_eq!(search(&store, workspace), Ok(Generation::New(0)));
    let (outcome, sent) = save(&store, workspace);
    assert!(matches!(outcome, Outcome::Saved { .. }), "{outcome:?}");
    assert!(created_at(&sent, workspace, 0), "{sent:?}");
}

/// S2's second save: it lands under the same Web clips, alone, at index 0.
#[test]
fn a_listed_web_clips_takes_the_clip_alone_newest_first() {
    let (store, workspace) = one_workspace();
    save(&store, workspace);
    assert_eq!(search(&store, workspace), Ok(Generation::Listed(0)));
    store.sent.borrow_mut().clear();
    let lists = Lookup::new(&store, Instant::now() + STORE_CALL);
    publish::publish(&store, &store, &lists, workspace, &a_capture(), "Web clips");
    let sent = store.sent.borrow();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].1.len(), 1, "Web clips is not sent again");
    assert_eq!(sent[0].1[0].parent, Some(web_clips(workspace, 0)));
    assert_eq!(sent[0].1[0].index, Some(0), "the newest first");
}

/// S2's third save: Web clips in Trash, so a new one is made.
#[test]
fn web_clips_in_trash_is_stepped_past() {
    let (store, workspace) = one_workspace();
    save(&store, workspace);
    store
        .state
        .borrow_mut()
        .list(workspace)
        .trash(web_clips(workspace, 0));
    assert_eq!(search(&store, workspace), Ok(Generation::New(1)));
    let (outcome, sent) = save(&store, workspace);
    assert!(matches!(outcome, Outcome::Saved { .. }), "{outcome:?}");
    assert!(created_at(&sent, workspace, 1), "{sent:?}");
}

/// §20 *Generations*: a Web clips page whose parent is in Trash is stepped
/// past, though its own stamp is clear.
#[test]
fn web_clips_under_a_page_in_trash_is_stepped_past() {
    let (store, workspace) = one_workspace();
    let folder = DocumentId::new();
    {
        let mut state = store.state.borrow_mut();
        state.publish(workspace, folder, None);
        state.publish(workspace, web_clips(workspace, 0), Some(folder));
        state.list(workspace).trash(folder);
    }
    assert_eq!(search(&store, workspace), Ok(Generation::New(1)));
}

/// Once held by this list and no longer (D34), with or without a known new
/// home; removed for good; located in another workspace.
#[test]
fn removed_purged_and_moved_generations_are_stepped_past() {
    let (store, workspace) = one_workspace();
    let other = WorkspaceId::new();
    {
        let mut state = store.state.borrow_mut();
        // 0: removed from this list; its new home is not known here.
        state
            .list(workspace)
            .removed
            .insert(web_clips(workspace, 0));
        // 1: removed for good: a purge event, and no entry left.
        state.list(workspace).purged.insert(web_clips(workspace, 1));
        // 2: located in another workspace, though this list never held it.
        state.locations.insert(web_clips(workspace, 2), other);
    }
    assert_eq!(search(&store, workspace), Ok(Generation::New(3)));
    let (outcome, sent) = save(&store, workspace);
    assert!(matches!(outcome, Outcome::Saved { .. }), "{outcome:?}");
    assert!(created_at(&sent, workspace, 3), "{sent:?}");
}

/// A purged id is never returned, even when nothing else marks it.
#[test]
fn a_purged_id_is_never_returned() {
    let (store, workspace) = one_workspace();
    for generation in 0..3 {
        store
            .state
            .borrow_mut()
            .list(workspace)
            .purged
            .insert(web_clips(workspace, generation));
    }
    assert_eq!(search(&store, workspace), Ok(Generation::New(3)));
}

/// Unknown history (D43): no generation not already listed can be told
/// apart from one this workspace once held, so nothing is sent and the save
/// is unconfirmed. A listed, live one is still used.
#[test]
fn unknown_history_leaves_the_save_unconfirmed_and_sends_nothing() {
    let (store, workspace) = one_workspace();
    store.state.borrow_mut().list(workspace).trimmed = true;
    assert_eq!(search(&store, workspace), Ok(Generation::Unclear(0)));
    let (outcome, sent) = save(&store, workspace);
    assert_eq!(outcome, unconfirmed());
    assert!(sent.is_empty());

    store
        .state
        .borrow_mut()
        .publish(workspace, web_clips(workspace, 0), None);
    assert_eq!(search(&store, workspace), Ok(Generation::Listed(0)));
}

/// Stepping past a generation in Trash and reaching one whose history is
/// unknown is unconfirmed too: there is no "next one is probably free".
#[test]
fn unknown_history_after_a_step_is_unconfirmed() {
    let (store, workspace) = one_workspace();
    {
        let mut state = store.state.borrow_mut();
        state.publish(workspace, web_clips(workspace, 0), None);
        state.list(workspace).trash(web_clips(workspace, 0));
        state.list(workspace).trimmed = true;
    }
    assert_eq!(search(&store, workspace), Ok(Generation::Unclear(1)));
}

/// The catalog places a generation in this workspace and the list read does
/// not hold it: a concurrent save listed it since that read (D36), or a
/// first write was interrupted (S8). It is not stepped past: the pair is
/// sent, and the Store decides.
#[test]
fn located_here_and_not_in_the_list_read_sends_the_pair() {
    let (store, workspace) = one_workspace();
    store
        .state
        .borrow_mut()
        .locations
        .insert(web_clips(workspace, 0), workspace);
    assert_eq!(search(&store, workspace), Ok(Generation::New(0)));
    let (_, sent) = save(&store, workspace);
    assert!(created_at(&sent, workspace, 0), "{sent:?}");
}

/// Unknown history decides before a location here does (D43).
#[test]
fn located_here_with_unknown_history_is_unconfirmed() {
    let (store, workspace) = one_workspace();
    {
        let mut state = store.state.borrow_mut();
        state.locations.insert(web_clips(workspace, 0), workspace);
        state.list(workspace).trimmed = true;
    }
    assert_eq!(search(&store, workspace), Ok(Generation::Unclear(0)));
    let (outcome, sent) = save(&store, workspace);
    assert_eq!(outcome, unconfirmed());
    assert!(sent.is_empty());
}

/// A catalog that cannot be read is not a fact: nothing is sent.
#[test]
fn a_location_that_cannot_be_read_sends_nothing() {
    let (store, workspace) = one_workspace();
    store.state.borrow_mut().locate_fails = true;
    assert_eq!(search(&store, workspace), Err(NotAFact));
    let (outcome, sent) = save(&store, workspace);
    assert_eq!(
        outcome,
        Outcome::Failed {
            code: Code::KoruUnavailable,
            cause: None
        }
    );
    assert!(sent.is_empty());
}

/// **Restored from Trash after a newer one exists** (TECHNICAL §7): clips go
/// to the lowest live generation again, and the newer one is left alone.
#[test]
fn a_restored_older_generation_takes_the_clips_again() {
    let (store, workspace) = one_workspace();
    {
        let mut state = store.state.borrow_mut();
        state.publish(workspace, web_clips(workspace, 0), None);
        state.list(workspace).trash(web_clips(workspace, 0));
        state.publish(workspace, web_clips(workspace, 1), None);
    }
    assert_eq!(search(&store, workspace), Ok(Generation::Listed(1)));
    store
        .state
        .borrow_mut()
        .list(workspace)
        .held
        .get_mut(&web_clips(workspace, 0))
        .unwrap()
        .trashed = false;
    assert_eq!(search(&store, workspace), Ok(Generation::Listed(0)));
}

/// §20 *Generations*: the 65th and the 1,000th creation after as many
/// removals. **No ceiling,** and the catalog is asked once: about the
/// generation the list says nothing of.
#[test]
fn the_sixty_fifth_and_the_thousandth_generation_are_reached() {
    for dead in [64u64, 999] {
        let (store, workspace) = one_workspace();
        {
            let mut state = store.state.borrow_mut();
            for generation in 0..dead {
                let id = web_clips(workspace, generation);
                // Each way a generation dies, in turn.
                match generation % 3 {
                    0 => {
                        state.list(workspace).remove(id);
                    }
                    1 => {
                        state.list(workspace).remove(id);
                        state.list(workspace).purged.insert(id);
                    }
                    _ => {
                        state.publish(workspace, id, None);
                        state.list(workspace).trash(id);
                    }
                }
            }
        }
        let lists = Lookup::new(&store, Instant::now() + STORE_CALL);
        assert_eq!(
            publish::generation(&lists, workspace),
            Ok(Generation::New(dead))
        );
        assert_eq!(lists.locates(), 1, "the catalog asked once");
        assert_eq!(lists.list_reads(), 1);
        let (outcome, sent) = save(&store, workspace);
        assert!(matches!(outcome, Outcome::Saved { .. }), "{outcome:?}");
        assert!(created_at(&sent, workspace, dead), "{sent:?}");
    }
}
