// SPDX-License-Identifier: MPL-2.0
use super::*;

#[test]
fn a_missing_mark_and_an_explicit_zero_survive_as_distinct_states() {
    let thread = ChatId::new();
    let mut older = ReplyBook::parse("");
    assert!(!older.unread(thread, 3));
    assert!(older.observe(thread, 3));
    assert!(!older.unread(thread, 3));
    assert!(!older.observe(thread, 4));
    assert!(older.unread(thread, 4));
    assert!(older.seen(thread, 4));
    assert!(!older.unread(thread, 4));
    let mut assigned = ReplyBook::default();
    assigned.seen(thread, 0);
    let restored = ReplyBook::parse(&assigned.to_storage());
    assert_eq!(restored.position(thread), Some(0));
    assert!(restored.unread(thread, 1));
}

#[test]
fn the_higher_position_survives_both_save_orders() {
    let id = ChatId::new();
    for (first, second) in [(10, 11), (11, 10)] {
        let mut a = ReplyBook::default();
        let mut b = ReplyBook::default();
        a.seen(id, first);
        b.seen(id, second);
        a.merge(b);
        let mut restored = ReplyBook::parse(&a.to_storage());
        assert_eq!(restored.position(id), Some(11));
        assert!(!restored.seen(id, 10));
        assert!(restored.forget(id));
        assert!(!restored.unread(id, 12));
    }
}

#[test]
fn entry_401_drops_the_oldest_change_and_corruption_is_local() {
    let mut book = ReplyBook::default();
    let ids = (0..=MAX_MARKS).map(|_| ChatId::new()).collect::<Vec<_>>();
    for &id in &ids[..MAX_MARKS] {
        book.seen(id, 0);
    }
    let mut incoming = ReplyBook::default();
    incoming.seen(ids[0], 2);
    book.merge(incoming);
    book.seen(ids[MAX_MARKS], 1);
    let restored = ReplyBook::parse(&format!(
        "broken,bad:3,{},{}:-4,{}:0",
        book.to_storage(),
        ids[0].to_storage(),
        ids[0].to_storage()
    ));
    assert_eq!(restored, book);
    assert_eq!(restored.position(ids[1]), None);
    assert_eq!(restored.position(ids[0]), Some(2));
    assert_eq!(restored.positions.len(), 400);
}
