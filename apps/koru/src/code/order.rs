// SPDX-License-Identifier: MPL-2.0

//! Device-local manual ordering for worktrees and sessions in the Projects
//! sidebar (`NavigatorMode::Code`).
//!
//! ## Ordering contract
//!
//! - **Worktrees (per project):** Absent until the user manually drags or
//!   nudges a worktree in that project. Once customized, any worktree (including
//!   the home / `main` worktree) keeps its chosen slot. Newly created or newly
//!   discovered worktrees not yet in the saved list appear at the **top** of the
//!   project (in their default automatic order). When *Hide inactive worktrees*
//!   is active, reordering visible worktrees permutes only the slots those
//!   visible worktrees occupy so hidden worktrees keep their exact relative
//!   positions when shown again.
//! - **Sessions (per worktree, or per local-folder project):** Koru AI chats and
//!   live terminal sessions share one unified sibling list and interleave freely.
//!   Once customized, newly started sessions not yet in the saved list append at
//!   the **bottom** (in their default chronological order).
//! - **Persistence:** Serialized as two single-line JSON strings in the
//!   per-profile device-local session file (`Settings::code_worktree_order` and
//!   `Settings::code_session_order`), empty when nothing is customized so no
//!   line is written. Parsing is tolerant: invalid or unrecognized entries are
//!   ignored rather than failing startup.

use std::collections::{BTreeMap, HashMap, HashSet};

use koru_chats_ui::ChatId;
use koru_git::normalize_path_for_compare;
use koru_session_protocol::{ProjectId, SessionId};

/// Unified identity for a session row shown under a worktree or local-folder
/// project in the Projects sidebar.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum CodeSessionKey {
    Chat(ChatId),
    Terminal(SessionId),
}

impl CodeSessionKey {
    /// Stable storage token (`c:<uuid>` or `t:<uuid>`).
    pub fn to_token(self) -> String {
        match self {
            Self::Chat(id) => format!("c:{id}"),
            Self::Terminal(id) => format!("t:{id}"),
        }
    }

    /// Parse a storage token written by [`to_token`](Self::to_token).
    pub fn parse_token(raw: &str) -> Option<Self> {
        if let Some(rest) = raw.strip_prefix("c:") {
            ChatId::parse(rest).map(Self::Chat)
        } else if let Some(rest) = raw.strip_prefix("t:") {
            rest.parse::<SessionId>().ok().map(Self::Terminal)
        } else {
            None
        }
    }
}

/// Normalized key identifying one worktree within a project's manual order.
pub fn worktree_item_key(worktree_path: &str, case_insensitive: bool) -> String {
    normalize_path_for_compare(worktree_path, case_insensitive)
}

/// Stable group key for sessions belonging to one worktree of `project`.
pub fn worktree_session_group_key(
    project: ProjectId,
    worktree_path: &str,
    case_insensitive: bool,
) -> String {
    format!(
        "w:{project}:{}",
        worktree_item_key(worktree_path, case_insensitive)
    )
}

/// Stable group key for sessions directly under a local-folder (non-Git or
/// Git-unavailable) project.
pub fn project_session_group_key(project: ProjectId) -> String {
    format!("p:{project}")
}

/// Manual worktree and session orders for the Projects sidebar.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CodeManualOrder {
    /// `project_id -> ordered normalized worktree paths`.
    worktrees: BTreeMap<ProjectId, Vec<String>>,
    /// `session_group_key -> ordered unified session keys (chats + terminals)`.
    sessions: BTreeMap<String, Vec<CodeSessionKey>>,
}

impl CodeManualOrder {
    /// Parse persisted single-line JSON strings from `Settings`. Never fails:
    /// empty or unreadable input yields an empty map for that half.
    pub fn parse(worktrees_raw: &str, sessions_raw: &str) -> Self {
        let mut worktrees = BTreeMap::new();
        if !worktrees_raw.trim().is_empty()
            && let Ok(raw_map) =
                serde_json::from_str::<BTreeMap<String, Vec<String>>>(worktrees_raw)
        {
            for (pid_str, list) in raw_map {
                let Ok(pid) = pid_str.parse::<ProjectId>() else {
                    continue;
                };
                let deduped = dedup_preserve_order(list.into_iter().filter(|s| !s.is_empty()));
                if !deduped.is_empty() {
                    worktrees.insert(pid, deduped);
                }
            }
        }

        let mut sessions = BTreeMap::new();
        if !sessions_raw.trim().is_empty()
            && let Ok(raw_map) = serde_json::from_str::<BTreeMap<String, Vec<String>>>(sessions_raw)
        {
            for (group, list) in raw_map {
                if group.is_empty() {
                    continue;
                }
                let deduped = dedup_preserve_order(
                    list.iter().filter_map(|t| CodeSessionKey::parse_token(t)),
                );
                if !deduped.is_empty() {
                    sessions.insert(group, deduped);
                }
            }
        }

        Self {
            worktrees,
            sessions,
        }
    }

    /// Encode worktree orders as single-line JSON, or empty when none are set.
    pub fn worktrees_to_storage(&self) -> String {
        if self.worktrees.is_empty() {
            return String::new();
        }
        let encoded: BTreeMap<String, &Vec<String>> = self
            .worktrees
            .iter()
            .filter(|(_, list)| !list.is_empty())
            .map(|(pid, list)| (pid.to_string(), list))
            .collect();
        if encoded.is_empty() {
            return String::new();
        }
        serde_json::to_string(&encoded).unwrap_or_default()
    }

    /// Encode session orders as single-line JSON, or empty when none are set.
    pub fn sessions_to_storage(&self) -> String {
        if self.sessions.is_empty() {
            return String::new();
        }
        let encoded: BTreeMap<&String, Vec<String>> = self
            .sessions
            .iter()
            .filter(|(_, list)| !list.is_empty())
            .map(|(group, list)| (group, list.iter().map(|k| k.to_token()).collect()))
            .collect();
        if encoded.is_empty() {
            return String::new();
        }
        serde_json::to_string(&encoded).unwrap_or_default()
    }

    pub fn has_custom_worktree_order(&self, project: ProjectId) -> bool {
        self.worktrees.get(&project).is_some_and(|v| !v.is_empty())
    }

    pub fn has_custom_session_order(&self, group_key: &str) -> bool {
        self.sessions.get(group_key).is_some_and(|v| !v.is_empty())
    }

    pub fn reset_worktree_order(&mut self, project: ProjectId) -> bool {
        self.worktrees.remove(&project).is_some()
    }

    pub fn reset_session_order(&mut self, group_key: &str) -> bool {
        self.sessions.remove(group_key).is_some()
    }

    /// Apply manual worktree ordering for `project` when set.
    ///
    /// Expects `items` in their default automatic order. Unseen (newly created)
    /// worktrees are placed at the **top** in their default order, followed by
    /// saved worktrees in their saved manual order.
    pub fn sort_worktrees<T>(
        &self,
        project: ProjectId,
        items: &mut Vec<T>,
        key_of: impl Fn(&T) -> String,
    ) {
        let Some(saved) = self.worktrees.get(&project) else {
            return;
        };
        let rank: HashMap<&str, usize> = saved
            .iter()
            .enumerate()
            .map(|(i, k)| (k.as_str(), i))
            .collect();
        let mut new_items = Vec::new();
        let mut saved_items: Vec<(usize, T)> = Vec::new();
        for item in items.drain(..) {
            let key = key_of(&item);
            if let Some(&idx) = rank.get(key.as_str()) {
                saved_items.push((idx, item));
            } else {
                new_items.push(item);
            }
        }
        saved_items.sort_by_key(|(idx, _)| *idx);
        items.extend(new_items);
        items.extend(saved_items.into_iter().map(|(_, item)| item));
    }

    /// Apply manual session ordering for `group_key` when set.
    ///
    /// Expects `items` in their default chronological order. Saved sessions
    /// come first in their manual order, and unseen (newly started) sessions
    /// append at the **bottom** in their default order.
    pub fn sort_sessions<T>(
        &self,
        group_key: &str,
        items: &mut Vec<T>,
        key_of: impl Fn(&T) -> CodeSessionKey,
    ) {
        let Some(saved) = self.sessions.get(group_key) else {
            return;
        };
        let rank: HashMap<CodeSessionKey, usize> =
            saved.iter().enumerate().map(|(i, &k)| (k, i)).collect();
        let mut saved_items: Vec<(usize, T)> = Vec::new();
        let mut new_items = Vec::new();
        for item in items.drain(..) {
            let key = key_of(&item);
            if let Some(&idx) = rank.get(&key) {
                saved_items.push((idx, item));
            } else {
                new_items.push(item);
            }
        }
        saved_items.sort_by_key(|(idx, _)| *idx);
        items.extend(saved_items.into_iter().map(|(_, item)| item));
        items.extend(new_items);
    }

    /// Commit a new ordering for the currently visible worktrees of `project`,
    /// preserving the exact slots of any hidden inactive worktrees in
    /// `full_before`.
    ///
    /// Returns `false` when nothing moved or when `visible_after` is not a
    /// valid permutation of `visible_before`.
    pub fn commit_visible_worktree_order(
        &mut self,
        project: ProjectId,
        full_before: &[String],
        visible_before: &[String],
        visible_after: &[String],
    ) -> bool {
        if visible_before == visible_after || !is_permutation_str(visible_before, visible_after) {
            return false;
        }
        let visible_set: HashSet<&str> = visible_before.iter().map(String::as_str).collect();
        let mut next = visible_after.iter().cloned();
        let mut merged = Vec::with_capacity(full_before.len());
        for key in full_before {
            if visible_set.contains(key.as_str()) {
                if let Some(replacement) = next.next() {
                    merged.push(replacement);
                }
            } else {
                merged.push(key.clone());
            }
        }
        // Any remaining keys (defensive, should not happen when visible_before ⊆ full_before).
        merged.extend(next);
        let deduped = dedup_preserve_order(merged);
        if deduped.is_empty() {
            return false;
        }
        self.worktrees.insert(project, deduped);
        true
    }

    /// Move `moved` one slot up (`up == true`) or down (`up == false`) among
    /// `visible_before`, preserving hidden worktrees' slots.
    pub fn nudge_visible_worktree(
        &mut self,
        project: ProjectId,
        full_before: &[String],
        visible_before: &[String],
        moved: &str,
        up: bool,
    ) -> bool {
        let Some(pos) = visible_before.iter().position(|k| k == moved) else {
            return false;
        };
        let target = if up {
            if pos == 0 {
                return false;
            }
            pos - 1
        } else {
            if pos + 1 >= visible_before.len() {
                return false;
            }
            pos + 1
        };
        let mut after = visible_before.to_vec();
        after.swap(pos, target);
        self.commit_visible_worktree_order(project, full_before, visible_before, &after)
    }

    /// Commit a new ordering for the sibling sessions in `group_key`.
    ///
    /// Returns `false` when nothing moved or when `after` is not a permutation
    /// of `before`.
    pub fn commit_session_order(
        &mut self,
        group_key: String,
        before: &[CodeSessionKey],
        after: &[CodeSessionKey],
    ) -> bool {
        if before == after || !is_permutation_copy(before, after) {
            return false;
        }
        let deduped = dedup_preserve_order(after.iter().copied());
        if deduped.is_empty() {
            return false;
        }
        self.sessions.insert(group_key, deduped);
        true
    }

    /// Move `moved` one slot up (`up == true`) or down (`up == false`) among
    /// `current` sibling sessions.
    pub fn nudge_session(
        &mut self,
        group_key: String,
        current: &[CodeSessionKey],
        moved: CodeSessionKey,
        up: bool,
    ) -> bool {
        let Some(pos) = current.iter().position(|&k| k == moved) else {
            return false;
        };
        let target = if up {
            if pos == 0 {
                return false;
            }
            pos - 1
        } else {
            if pos + 1 >= current.len() {
                return false;
            }
            pos + 1
        };
        let mut after = current.to_vec();
        after.swap(pos, target);
        self.commit_session_order(group_key, current, &after)
    }

    /// Prune entries belonging to deleted projects (call only after the host
    /// project catalog has reported at least once).
    pub fn prune_projects(&mut self, live_projects: &HashSet<ProjectId>) -> bool {
        let mut changed = false;
        let before_wt = self.worktrees.len();
        self.worktrees.retain(|pid, _| live_projects.contains(pid));
        changed |= self.worktrees.len() != before_wt;

        let before_sess = self.sessions.len();
        self.sessions.retain(|group, _| {
            group_owner_project(group).is_none_or(|pid| live_projects.contains(&pid))
        });
        changed |= self.sessions.len() != before_sess;
        changed
    }

    /// Prune removed worktrees for one project once that project's live
    /// worktree listing has arrived.
    pub fn prune_project_worktrees(
        &mut self,
        project: ProjectId,
        live_wt_keys: &HashSet<String>,
    ) -> bool {
        let mut changed = false;
        if let Some(list) = self.worktrees.get_mut(&project) {
            let before = list.len();
            list.retain(|k| live_wt_keys.contains(k));
            changed |= list.len() != before;
            if list.is_empty() {
                self.worktrees.remove(&project);
                changed = true;
            }
        }
        let prefix = format!("w:{project}:");
        let before_sess = self.sessions.len();
        self.sessions.retain(|group, _| {
            let Some(wt_key) = group.strip_prefix(&prefix) else {
                return true;
            };
            live_wt_keys.contains(wt_key)
        });
        changed |= self.sessions.len() != before_sess;
        changed
    }

    /// Prune exited terminal sessions once the session host has reported its
    /// live session catalog. AI chat keys are retained because chat history
    /// loads asynchronously and persists across sessions.
    pub fn prune_live_terminals(&mut self, live_terminals: &HashSet<SessionId>) -> bool {
        let mut changed = false;
        let mut empty_groups = Vec::new();
        for (group, list) in &mut self.sessions {
            let before = list.len();
            list.retain(|key| match key {
                CodeSessionKey::Chat(_) => true,
                CodeSessionKey::Terminal(id) => live_terminals.contains(id),
            });
            if list.len() != before {
                changed = true;
            }
            if list.is_empty() {
                empty_groups.push(group.clone());
            }
        }
        for group in empty_groups {
            self.sessions.remove(&group);
            changed = true;
        }
        changed
    }
}

fn group_owner_project(group: &str) -> Option<ProjectId> {
    if let Some(rest) = group.strip_prefix("p:") {
        rest.parse::<ProjectId>().ok()
    } else if let Some(rest) = group.strip_prefix("w:") {
        let (pid, _) = rest.split_once(':')?;
        pid.parse::<ProjectId>().ok()
    } else {
        None
    }
}

fn dedup_preserve_order<T: Eq + std::hash::Hash + Clone>(
    items: impl IntoIterator<Item = T>,
) -> Vec<T> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for item in items {
        if seen.insert(item.clone()) {
            out.push(item);
        }
    }
    out
}

fn is_permutation_str(a: &[String], b: &[String]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut sa: Vec<&str> = a.iter().map(String::as_str).collect();
    let mut sb: Vec<&str> = b.iter().map(String::as_str).collect();
    sa.sort_unstable();
    sb.sort_unstable();
    sa == sb
}

fn is_permutation_copy<T: Ord + Copy>(a: &[T], b: &[T]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut sa = a.to_vec();
    let mut sb = b.to_vec();
    sa.sort_unstable();
    sb.sort_unstable();
    sa == sb
}

#[cfg(test)]
mod tests;
