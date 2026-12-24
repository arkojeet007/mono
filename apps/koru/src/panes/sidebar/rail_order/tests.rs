// SPDX-License-Identifier: MPL-2.0

use super::*;
use NavigatorMode::*;

/// Nothing saved, or nothing readable, is the default order — and the
/// default order writes no line.
#[test]
fn an_empty_or_unreadable_line_is_the_default_order() {
    for line in ["", " ", ",,", "nonsense"] {
        assert_eq!(RailOrder::parse(line), RailOrder::default(), "{line:?}");
    }
    assert_eq!(RailOrder::default().to_storage(), "");
}

/// **The merge.** The views the line names keep its order; a token this build
/// does not know is dropped; a view the line does not name — newer than the
/// line — is appended where [`NavigatorMode::ALL`] puts it relative to the
/// other missing ones; a repeat counts once.
#[test]
fn saved_order_wins_unknown_tokens_drop_and_new_views_append_in_default_order() {
    let order = RailOrder::parse("chats, library,from-a-newer-build,tasks,chats");
    let mut want = vec![Chats, Library, Tasks];
    want.extend(
        NavigatorMode::ALL
            .into_iter()
            .filter(|m| !matches!(m, Chats | Library | Tasks)),
    );
    assert_eq!(order.0, want);
    // Every view this build knows, once.
    assert_eq!(order.0.len(), NavigatorMode::ALL.len());
}

/// **Documents and Files became the Library** (Library PLAN.final §5.2): a
/// saved line naming either, or both, reads as the Library in the first of
/// their slots, and the line written back names it once.
#[test]
fn documents_and_files_read_as_the_library_in_the_first_slot() {
    let order = RailOrder::parse("chats,files,tasks,documents");
    assert_eq!(&order.0[..3], &[Chats, Library, Tasks]);
    assert_eq!(order.0.iter().filter(|m| **m == Library).count(), 1);
    assert!(order.to_storage().starts_with("chats,library,tasks,"));
}

/// What is written reads back as the same order.
#[test]
fn a_saved_order_round_trips() {
    let order = RailOrder::parse("tasks,chats,library");
    let line = order.to_storage();
    assert!(line.starts_with("tasks,chats,library,"), "{line}");
    assert_eq!(RailOrder::parse(&line), order);
}

/// **Home stays hidden, wherever the line puts it.** It is in the stored
/// order — so a build that shows it would keep its place — but never among
/// the views this build draws.
#[test]
fn home_is_never_shown_however_the_line_orders_it() {
    koru_features::testing::with(koru_features::Features::ALL_ON, || {
        let order = RailOrder::parse("home,chats,library");
        assert!(!order.visible().contains(&Home), "{:?}", order.visible());
        assert_eq!(&order.visible()[..2], &[Chats, Library]);
    });
}

/// A move permutes the shown views among the slots they hold; a hidden view
/// keeps its own slot, and a list that is not a permutation is refused.
#[test]
fn reordering_the_shown_views_leaves_the_hidden_ones_in_place() {
    koru_features::testing::with(koru_features::Features::ALL_ON, || {
        let mut order = RailOrder::default();
        let shown = order.visible();
        assert_eq!(&shown[..2], &[Library, Tasks]);
        let mut swapped = shown.clone();
        swapped.swap(0, 1);
        assert!(order.set_visible(&swapped));
        assert_eq!(order.visible(), swapped);
        assert_eq!(order.0[0], Home, "the hidden view kept its slot");
        assert_eq!(&order.0[1..3], &[Tasks, Library]);

        assert!(!order.set_visible(&swapped[1..]), "a view lost");
        let mut doubled = swapped.clone();
        doubled[1] = doubled[0];
        assert!(!order.set_visible(&doubled), "a view doubled");
        let mut hidden = swapped.clone();
        hidden[0] = Home;
        assert!(!order.set_visible(&hidden), "a hidden view drawn");
        assert_eq!(order.visible(), swapped, "unchanged");
    });
}
