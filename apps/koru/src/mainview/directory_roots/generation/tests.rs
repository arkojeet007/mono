// SPDX-License-Identifier: MPL-2.0

use super::*;

fn target(name: &str) -> DirectoryTarget {
    DirectoryTarget {
        root: koru_store_core::ids::DirectoryRootId::from_uuid(uuid::Uuid::nil()),
        relative: koru_api_client::directory_roots::DirectoryPath::from_path(std::path::Path::new(
            name,
        )),
    }
}

#[test]
fn equal_revision_lifecycle_uses_request_order() {
    let mut gate = Generations::default();
    let old = gate.issue(Kind::Catalog);
    let new = gate.issue(Kind::Catalog);
    assert!(gate.accept_snapshot(&new, 7));
    assert!(!gate.accept_snapshot(&old, 7));
}

#[test]
fn delayed_resolve_cannot_replace_newer_attachment() {
    let mut gate = Generations::default();
    let id = gate.begin_launch();
    let resolve = gate.issue(Kind::Launch(id));
    let attach = gate.issue(Kind::Mutation(id));
    assert!(gate.accept_snapshot(&attach, 9));
    assert!(!gate.accept_snapshot(&resolve, 8));
}

#[test]
fn only_newest_read_of_same_target_wins() {
    let mut gate = Generations::default();
    let old = gate.issue(Kind::Listing(target("folder")));
    let independent = gate.issue(Kind::Listing(target("another")));
    let refresh = gate.issue(Kind::Listing(target("folder")));
    assert!(!gate.is_current(&old));
    assert!(gate.is_current(&refresh));
    assert!(gate.is_current(&independent));
}

#[test]
fn switching_away_and_back_does_not_revive_old_listing() {
    let mut gate = Generations::default();
    let old = gate.issue(Kind::Listing(target("folder")));
    gate.workspace_changed();
    gate.workspace_changed();
    let fresh = gate.issue(Kind::Listing(target("folder")));
    assert!(!gate.is_current(&old));
    assert!(gate.is_current(&fresh));
}

#[test]
fn canceled_launch_and_its_error_cannot_touch_new_intent() {
    let mut gate = Generations::default();
    let first = gate.begin_launch();
    let stale = gate.issue(Kind::Launch(first));
    gate.cancel_launch();
    let second = gate.begin_launch();
    assert!(!gate.is_current(&stale));
    assert!(gate.launch_is_current(second));
}

#[test]
fn canceled_mutation_can_update_truth_but_cannot_navigate() {
    let mut gate = Generations::default();
    let id = gate.begin_launch();
    let attach = gate.issue(Kind::Mutation(id));
    gate.cancel_launch();
    let other = gate.begin_launch();
    assert!(attach.is_mutation());
    assert!(gate.accept_snapshot(&attach, 10));
    assert!(!gate.is_current(&attach));
    assert!(gate.launch_is_current(other));
}

#[test]
fn an_older_step_of_same_launch_cannot_cancel_its_newer_step() {
    let mut gate = Generations::default();
    let id = gate.begin_launch();
    let resolve = gate.issue(Kind::Launch(id));
    let attach = gate.issue(Kind::Mutation(id));
    assert!(!gate.is_current(&resolve));
    assert!(gate.is_current(&attach));
}

#[test]
fn removed_or_relinked_root_invalidates_its_old_listing() {
    let mut gate = Generations::default();
    let target = target("folder");
    let old = gate.issue(Kind::Listing(target.clone()));
    gate.invalidate_root(target.root);
    assert!(!gate.is_current(&old));
    let fresh = gate.issue(Kind::Listing(target));
    assert!(gate.is_current(&fresh));
}
