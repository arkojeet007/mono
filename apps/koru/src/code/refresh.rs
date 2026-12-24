// SPDX-License-Identifier: MPL-2.0

//! Bounded per-window refresh coordinator for Koru Projects (§5, §13).
//!
//! Guarantees:
//! - At most one refresh runs at a time per window.
//! - Any number of triggers arriving while a refresh is in flight collapse into
//!   a single follow-up refresh once the current one finishes.
//! - Every refresh carries a monotonically increasing request id; answers for
//!   older requests, removed projects, or a closed view are dropped so a slow
//!   answer never replaces newer rows.

use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

use koru_session_backend::{CodeRequest, InteractionSender};
use koru_session_protocol::ProjectId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Discovery {
    Loading(Instant),
    Slow(Instant),
    Failed,
}

const SLOW_AFTER: Duration = Duration::from_secs(5);

/// Periodic refresh cadence while the Code view is visible (§5: 60 s).
pub const VISIBLE_REFRESH_INTERVAL: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, Default)]
pub struct RefreshCoordinator {
    next_id: u64,
    active_epoch: Option<u64>,
    in_flight_requests: HashSet<u64>,
    follow_up: bool,
    visible: bool,
    last_completed: Option<Instant>,
    // The backend has one serial read lane. Keep waiting work here so a
    // project the user opens can jump ahead of background status reads.
    queue: VecDeque<CodeRequest>,
    listing: Option<(u64, ProjectId)>,
    pub discovery: HashMap<ProjectId, Discovery>,
}

impl RefreshCoordinator {
    pub fn new() -> Self {
        Self::default()
    }

    /// Notify whether the Code navigator is currently visible.
    pub fn set_visible(&mut self, visible: bool) {
        self.visible = visible;
        if !visible {
            // Drop any pending follow-up and ignore late replies from before close.
            self.active_epoch = None;
            self.in_flight_requests.clear();
            self.queue.clear();
            self.listing = None;
            self.discovery.clear();
            self.follow_up = false;
        }
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    #[cfg(test)]
    pub fn is_in_flight(&self) -> bool {
        self.active_epoch.is_some()
    }

    /// Request a refresh. Returns `Some(epoch)` when the caller should start
    /// dispatching requests now, or `None` when a refresh is already running
    /// (in which case a single follow-up is armed) or the view is closed.
    pub fn trigger(&mut self) -> Option<u64> {
        if !self.visible {
            return None;
        }
        if self.active_epoch.is_some() {
            self.follow_up = true;
            return None;
        }
        self.next_id = self.next_id.saturating_add(1);
        let epoch = self.next_id;
        self.active_epoch = Some(epoch);
        self.in_flight_requests.clear();
        self.follow_up = false;
        Some(epoch)
    }

    pub fn schedule(&mut self, project: ProjectId, priority: bool, now: Instant) {
        if !self.visible || self.listing.is_some_and(|(_, id)| id == project) {
            return;
        }
        if self.active_epoch.is_none() {
            self.trigger();
        }
        if matches!(
            self.discovery.get(&project),
            Some(Discovery::Loading(_) | Discovery::Slow(_))
        ) {
            if !priority {
                return;
            }
            self.queue.retain(
                |req| !matches!(req, CodeRequest::ListWorktrees {project: id} if *id == project),
            );
        } else {
            self.discovery.insert(project, Discovery::Loading(now));
        }
        let request = CodeRequest::ListWorktrees { project };
        if priority {
            self.queue.push_front(request);
        } else {
            self.queue.push_back(request);
        }
    }

    pub fn schedule_statuses(
        &mut self,
        project: ProjectId,
        rows: &[koru_session_protocol::WorktreeSummary],
    ) {
        self.queue.retain(
            |req| !matches!(req, CodeRequest::WorktreeStatus {project: id, ..} if *id == project),
        );
        self.queue
            .extend(
                rows.iter()
                    .filter(|wt| !wt.missing)
                    .map(|wt| CodeRequest::WorktreeStatus {
                        project,
                        path: wt.path.clone(),
                    }),
            );
    }

    pub fn dispatch(&mut self, sender: Option<&InteractionSender>) -> bool {
        while self.in_flight_requests.is_empty() {
            let Some(request) = self.queue.pop_front() else {
                return self.finish_if_empty(Instant::now());
            };
            let id = self.alloc_request_id();
            if let CodeRequest::ListWorktrees { project } = &request {
                self.listing = Some((id, *project));
            }
            if sender.is_some_and(|sender| sender.code_request(id, request)) {
                break;
            }
            self.complete_listing(id, false);
            self.in_flight_requests.remove(&id);
        }
        false
    }

    pub fn complete_listing(&mut self, request: u64, success: bool) {
        if let Some((id, project)) = self.listing
            && id == request
        {
            self.listing = None;
            if success {
                self.discovery.remove(&project);
            } else {
                self.discovery.insert(project, Discovery::Failed);
            }
        }
    }

    pub fn accepts(&self, id: u64) -> bool {
        self.visible && self.in_flight_requests.contains(&id)
    }

    pub fn retain_projects(&mut self, live: &HashSet<ProjectId>) {
        self.discovery.retain(|id, _| live.contains(id));
        self.queue.retain(|req| match req {
            CodeRequest::ListWorktrees { project }
            | CodeRequest::WorktreeStatus { project, .. } => live.contains(project),
            _ => false,
        });
    }

    /// Allocate a per-RPC request id belonging to the active refresh epoch.
    pub fn alloc_request_id(&mut self) -> u64 {
        self.next_id = self.next_id.saturating_add(1);
        let id = self.next_id;
        if self.active_epoch.is_some() {
            self.in_flight_requests.insert(id);
        }
        id
    }

    /// Allocate a standalone request id (for mutations like create/remove/check
    /// that do not participate in the refresh single-flight gate).
    pub fn alloc_standalone_id(&mut self) -> u64 {
        self.next_id = self.next_id.saturating_add(1);
        self.next_id
    }

    /// Record completion of a refresh request id.
    ///
    /// Returns `(accepted, should_run_follow_up)`:
    /// - `accepted` is `false` if the answer belongs to an older refresh or a
    ///   view that closed (the caller MUST drop the payload).
    /// - `should_run_follow_up` is `true` when the last in-flight request of
    ///   this refresh just completed and at least one trigger arrived while it
    ///   was running.
    pub fn finish_request(&mut self, request_id: u64, now: Instant) -> (bool, bool) {
        if !self.visible || !self.in_flight_requests.remove(&request_id) {
            return (false, false);
        }
        if self.in_flight_requests.is_empty() && self.queue.is_empty() {
            self.active_epoch = None;
            self.last_completed = Some(now);
            let follow_up = std::mem::take(&mut self.follow_up);
            (true, follow_up)
        } else {
            (true, false)
        }
    }

    /// Complete an empty refresh (e.g. zero projects to query).
    pub fn finish_if_empty(&mut self, now: Instant) -> bool {
        if self.active_epoch.is_some()
            && self.in_flight_requests.is_empty()
            && self.queue.is_empty()
        {
            self.active_epoch = None;
            self.last_completed = Some(now);
            return std::mem::take(&mut self.follow_up);
        }
        false
    }

    /// Next periodic refresh deadline while the Code view is visible (§5).
    pub fn next_deadline(&self) -> Option<Instant> {
        if !self.visible || self.active_epoch.is_some() {
            return None;
        }
        self.last_completed.map(|t| t + VISIBLE_REFRESH_INTERVAL)
    }

    pub fn slow_deadline(&self) -> Option<Instant> {
        self.discovery
            .values()
            .filter_map(|state| match state {
                Discovery::Loading(start) => Some(*start + SLOW_AFTER),
                _ => None,
            })
            .min()
    }

    pub fn mark_slow(&mut self, now: Instant) {
        for state in self.discovery.values_mut() {
            if let Discovery::Loading(start) = *state
                && now >= start + SLOW_AFTER
            {
                *state = Discovery::Slow(start);
            }
        }
    }

    /// Whether a project id is still valid for accepting status/list answers.
    pub fn project_is_known(project: ProjectId, known_projects: &[ProjectId]) -> bool {
        known_projects.contains(&project)
    }
}
