// SPDX-License-Identifier: MPL-2.0

use std::collections::HashSet;

use koru_chats_ui::ChatId;
use koru_session_protocol::{ProjectId, SessionId};

use super::*;

#[test]
fn worktree_sort_places_new_worktrees_at_top_and_preserves_saved_order() {
    let pid = ProjectId::mint();
    let mut order = CodeManualOrder::default();
    let full = vec![
        "d:/repo".to_owned(),
        "d:/repo/.wt/a".to_owned(),
        "d:/repo/.wt/b".to_owned(),
    ];
    // Move `b` above `main` (`d:/repo`).
    assert!(order.commit_visible_worktree_order(
        pid,
        &full,
        &full,
        &[
            "d:/repo/.wt/b".to_owned(),
            "d:/repo".to_owned(),
            "d:/repo/.wt/a".to_owned()
        ]
    ));
    assert!(order.has_custom_worktree_order(pid));

    // A brand-new worktree `c` arrives (in default order after `d:/repo`).
    let mut items = vec![
        "d:/repo".to_owned(),
        "d:/repo/.wt/a".to_owned(),
        "d:/repo/.wt/b".to_owned(),
        "d:/repo/.wt/c".to_owned(),
    ];
    order.sort_worktrees(pid, &mut items, |s| s.clone());
    assert_eq!(
        items,
        vec!["d:/repo/.wt/c", "d:/repo/.wt/b", "d:/repo", "d:/repo/.wt/a"],
        "new worktrees land at the top; saved ones keep their manual slots"
    );
}

#[test]
fn reordering_visible_worktrees_preserves_hidden_worktrees_slots() {
    let pid = ProjectId::mint();
    let mut order = CodeManualOrder::default();
    // Hidden inactive worktrees sit at indices 1 and 3.
    let full = vec![
        "wt/a".to_owned(),
        "wt/hidden-1".to_owned(),
        "wt/b".to_owned(),
        "wt/hidden-2".to_owned(),
        "wt/c".to_owned(),
    ];
    let visible = vec!["wt/a".to_owned(), "wt/b".to_owned(), "wt/c".to_owned()];
    // Nudge `c` up past `b` while hidden-1 and hidden-2 are filtered out.
    assert!(order.nudge_visible_worktree(pid, &full, &visible, "wt/c", true));

    let mut all = full.clone();
    order.sort_worktrees(pid, &mut all, |s| s.clone());
    assert_eq!(
        all,
        vec!["wt/a", "wt/hidden-1", "wt/c", "wt/hidden-2", "wt/b"],
        "hidden worktrees stay in indices 1 and 3 while visible slots swap"
    );
}

#[test]
fn session_sort_interleaves_chats_and_terminals_and_appends_new_sessions_at_bottom() {
    let pid = ProjectId::mint();
    let group = worktree_session_group_key(pid, "D:\\repo\\.wt\\imp", true);
    let chat = CodeSessionKey::Chat(ChatId::new());
    let term_a = CodeSessionKey::Terminal(SessionId::mint());
    let term_b = CodeSessionKey::Terminal(SessionId::mint());
    let fresh_term = CodeSessionKey::Terminal(SessionId::mint());

    let mut order = CodeManualOrder::default();
    let before = vec![chat, term_a, term_b];
    // Move `term_b` between `chat` and `term_a`.
    assert!(order.nudge_session(group.clone(), &before, term_b, true));
    assert!(order.has_custom_session_order(&group));

    let mut items = vec![chat, term_a, term_b, fresh_term];
    order.sort_sessions(&group, &mut items, |&k| k);
    assert_eq!(
        items,
        vec![chat, term_b, term_a, fresh_term],
        "saved sessions keep interleaved order; new sessions append at bottom"
    );
}

#[test]
fn noop_reorder_does_not_mark_project_or_session_group_as_customized() {
    let pid = ProjectId::mint();
    let mut order = CodeManualOrder::default();
    let wts = vec!["wt/a".to_owned(), "wt/b".to_owned()];
    assert!(!order.commit_visible_worktree_order(pid, &wts, &wts, &wts));
    assert!(!order.has_custom_worktree_order(pid));
    assert!(!order.nudge_visible_worktree(pid, &wts, &wts, "wt/a", true));
    assert!(!order.nudge_visible_worktree(pid, &wts, &wts, "wt/b", false));
    assert!(!order.has_custom_worktree_order(pid));

    let group = project_session_group_key(pid);
    let s1 = CodeSessionKey::Terminal(SessionId::mint());
    let s2 = CodeSessionKey::Terminal(SessionId::mint());
    assert!(!order.commit_session_order(group.clone(), &[s1, s2], &[s1, s2]));
    assert!(!order.has_custom_session_order(&group));
}

#[test]
fn storage_round_trips_windows_paths_and_ignores_corrupt_input() {
    let pid = ProjectId::mint();
    let chat = CodeSessionKey::Chat(ChatId::new());
    let term = CodeSessionKey::Terminal(SessionId::mint());
    let group = worktree_session_group_key(pid, r"D:\My Projects\koru-mono\.wt\café", true);

    let mut order = CodeManualOrder::default();
    assert_eq!(order.worktrees_to_storage(), "");
    assert_eq!(order.sessions_to_storage(), "");

    let wt_a = worktree_item_key(r"D:\My Projects\koru-mono\.wt\café", true);
    let wt_b = worktree_item_key(r"D:\My Projects\koru-mono", true);
    assert!(order.commit_visible_worktree_order(
        pid,
        &[wt_b.clone(), wt_a.clone()],
        &[wt_b.clone(), wt_a.clone()],
        &[wt_a.clone(), wt_b.clone()],
    ));
    assert!(order.commit_session_order(group.clone(), &[chat, term], &[term, chat]));

    let wt_raw = order.worktrees_to_storage();
    let sess_raw = order.sessions_to_storage();
    assert!(!wt_raw.contains('\n') && !wt_raw.contains('\r'));
    assert!(!sess_raw.contains('\n') && !sess_raw.contains('\r'));

    let back = CodeManualOrder::parse(&wt_raw, &sess_raw);
    assert_eq!(back, order);

    let corrupt = CodeManualOrder::parse("{not json", "garbage");
    assert_eq!(corrupt, CodeManualOrder::default());
}

#[test]
fn pruning_drops_deleted_projects_removed_worktrees_and_exited_terminals() {
    let keep_pid = ProjectId::mint();
    let drop_pid = ProjectId::mint();
    let keep_wt = worktree_item_key("d:/repo/.wt/keep", true);
    let drop_wt = worktree_item_key("d:/repo/.wt/gone", true);
    let keep_group = worktree_session_group_key(keep_pid, "d:/repo/.wt/keep", true);
    let drop_wt_group = worktree_session_group_key(keep_pid, "d:/repo/.wt/gone", true);
    let drop_proj_group = project_session_group_key(drop_pid);

    let chat = CodeSessionKey::Chat(ChatId::new());
    let live_term = CodeSessionKey::Terminal(SessionId::mint());
    let dead_term = CodeSessionKey::Terminal(SessionId::mint());
    let CodeSessionKey::Terminal(live_tid) = live_term else {
        unreachable!()
    };

    let mut order = CodeManualOrder::default();
    order.commit_visible_worktree_order(
        keep_pid,
        &[keep_wt.clone(), drop_wt.clone()],
        &[keep_wt.clone(), drop_wt.clone()],
        &[drop_wt.clone(), keep_wt.clone()],
    );
    order.commit_visible_worktree_order(
        drop_pid,
        &["x".into(), "y".into()],
        &["x".into(), "y".into()],
        &["y".into(), "x".into()],
    );
    order.commit_session_order(
        keep_group.clone(),
        &[chat, live_term, dead_term],
        &[dead_term, live_term, chat],
    );
    order.commit_session_order(
        drop_wt_group.clone(),
        &[chat, live_term],
        &[live_term, chat],
    );
    order.commit_session_order(
        drop_proj_group.clone(),
        &[chat, live_term],
        &[live_term, chat],
    );

    assert!(order.prune_projects(&HashSet::from([keep_pid])));
    assert!(!order.has_custom_worktree_order(drop_pid));
    assert!(!order.has_custom_session_order(&drop_proj_group));

    assert!(order.prune_project_worktrees(keep_pid, &HashSet::from([keep_wt.clone()])));
    assert!(order.has_custom_worktree_order(keep_pid));
    assert!(!order.has_custom_session_order(&drop_wt_group));

    assert!(order.prune_live_terminals(&HashSet::from([live_tid])));
    let mut items = vec![chat, live_term];
    order.sort_sessions(&keep_group, &mut items, |&k| k);
    assert_eq!(items, vec![live_term, chat], "live terminal & chat kept");
}
