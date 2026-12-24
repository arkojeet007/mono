// SPDX-License-Identifier: MPL-2.0

//! Recoverable local cleanup after either a device-local removal or a hosted
//! Profile deletion.
//!
//! Hosted deletion is server-first. This module owns every later local stage
//! and acknowledges each durable boundary back to the Agent journal. Keeping
//! the sequence outside `app.rs` makes it one resumable workflow rather than a
//! set of UI callbacks that happen to run in the right order.

use super::*;
use koru_store_core::ids::RemovalAttemptId;
use koru_store_core::profile_removal::RemovalKind;

/// Select only a remaining catalog entry. `None` means return to required
/// workspace setup; remembered identities must never resurrect the last one.
fn profile_after_removal(
    removed: koru_core::ProfileId,
    recent: &[koru_core::ProfileId],
    catalog: impl Iterator<Item = koru_core::ProfileId> + Clone,
) -> Option<koru_core::ProfileId> {
    recent
        .iter()
        .copied()
        .find(|candidate| *candidate != removed && catalog.clone().any(|id| id == *candidate))
        .or_else(|| catalog.filter(|id| *id != removed).next())
}

pub(super) struct ProfileRemovalCleanup {
    pub(super) profile: koru_core::ProfileId,
    pub(super) result: Result<(), String>,
}

/// A durable removal can finish while independent file buffers keep its window
/// alive. Cancellation does not certify that navigation has completed.
#[derive(Default)]
pub(super) struct DeferredRemovalNavigation(Option<koru_core::ProfileId>);

impl DeferredRemovalNavigation {
    fn begin(&mut self, removed: koru_core::ProfileId) {
        self.0 = Some(removed);
    }

    fn complete(
        &mut self,
        current: Option<koru_core::ProfileId>,
        exiting: bool,
    ) -> Option<koru_core::ProfileId> {
        let removed = self.0?;
        if !exiting && current == Some(removed) {
            return None;
        }
        self.0.take()
    }
}

pub(super) struct ProfileCascadeCompletion {
    pub(super) profile: koru_core::ProfileId,
    pub(super) result: Result<CascadeReady, CascadeFailure>,
}

pub(super) enum CascadeReady {
    Complete(RemovalAttemptId),
    AlreadyRemoved,
    /// The shared deletion batch committed (root-catalog §6.1): the Profile
    /// is hidden and its captured workspaces are in the Trash together.
    /// What follows is the same local cleanup a removal gets.
    Deleted,
}

/// Why a cascade stopped, as the code the Profiles page words.
///
/// Two codes because the two failures want opposite advice. One that stopped
/// part-way (the Store or Gateway refused, or went away) can be retried and
/// carries on from where it got to. One this window was not *permitted* to
/// run — no first-party grant, so `workspace.destroy` was never admitted
/// (ADR-267) — fails identically on every retry, and telling somebody to try
/// again would send them round the same loop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CascadeFailure {
    NotPermitted,
    Unsupported,
    Incomplete,
    /// The Store refused the deletion batch because the workspaces under the
    /// Profile changed after the preview was shown (`idempotency_conflict`,
    /// root-catalog §6.1). Nothing moved; the page refreshes the preview and
    /// asks again.
    StalePreview,
}

impl CascadeFailure {
    pub(super) fn code(self) -> &'static str {
        match self {
            Self::NotPermitted => "profile_cascade_not_permitted",
            Self::Unsupported => "profile_cascade_unsupported",
            Self::Incomplete => "profile_cascade_incomplete",
            Self::StalePreview => "profile_deletion_preview_stale",
        }
    }
}

/// **Delete a Profile as the shared batch** (root-catalog §6.1, §6.3) over
/// the preview the person confirmed. The Store commits the Profile's deletion
/// fact, one on every captured workspace, their Trash projections and the
/// local application job in one transaction, or refuses: a stale preview is
/// [`CascadeFailure::StalePreview`], a Profile already gone is verified as
/// such, and anything else is retryable. The device-local cleanup that
/// follows (settings, the remembered Profile) is the same as a removal's.
fn delete_profile_batch(
    root: Option<&std::path::Path>,
    profile: koru_core::ProfileId,
    preview: &koru_api_client::ProfileDeletionPreview,
) -> Result<CascadeReady, CascadeFailure> {
    let client = cascade_client(root)?;
    // Checked first, so an unvouched window is told so rather than refused
    // by the Store's scope check with a less useful word.
    if !client.catalog().may_destroy() {
        return Err(CascadeFailure::NotPermitted);
    }
    let store_profile = koru_store_core::ids::ProfileId::from_uuid(profile.as_uuid());
    match client.store().delete_profile(store_profile, preview) {
        Ok(_batch) => Ok(CascadeReady::Deleted),
        Err(error) if error.code() == koru_store_core::Code::IdempotencyConflict => {
            Err(CascadeFailure::StalePreview)
        }
        Err(error)
            if matches!(
                error.code(),
                koru_store_core::Code::ProfileNotFound | koru_store_core::Code::ProfileRemoved
            ) =>
        {
            verify_removed(&client, store_profile).map(|()| CascadeReady::AlreadyRemoved)
        }
        Err(_) => Err(CascadeFailure::Incomplete),
    }
}

pub(super) struct ProfileOfflineCompletion {
    pub(super) profile: koru_core::ProfileId,
    pub(super) result: Result<(), String>,
}

/// Whether a Profile that left the catalog is a shared deletion the Store
/// can list (root-catalog Plan 2.2). `deleted: false` is a real answer —
/// a device-local removal in another window, or a Store that could not be
/// asked — and leaves the window alone.
pub(super) struct RemoteDeletionCheck {
    pub(super) profile: koru_core::ProfileId,
    pub(super) deleted: bool,
}

/// Ask the Store whether `profile` carries an active shared deletion. Off
/// the loop: a gateway round trip. A read, so it asks for the reading
/// scopes only — a window the Agent will not vouch for the destructive
/// scope still has to settle when its Profile is gone.
fn remote_deletion_confirmed(
    root: Option<&std::path::Path>,
    profile: koru_core::ProfileId,
) -> bool {
    const SCOPES: &[&str] = &["store.read_documents", "store.manage_workspaces"];
    let segment = koru_workspace::fromstore::segment();
    let client = match root {
        Some(root) => koru_api_client::Client::connect_at_first_party(segment, root, SCOPES),
        None => koru_api_client::Client::connect_first_party(segment, SCOPES),
    };
    let Ok(client) = client else {
        return false;
    };
    let store_profile = koru_store_core::ids::ProfileId::from_uuid(profile.as_uuid());
    client
        .store()
        .profile_deletions()
        .map(|deletions| {
            deletions
                .iter()
                .any(|listing| listing.deletion.profile == store_profile)
        })
        .unwrap_or(false)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HostedProfileRemovalSource {
    Origin,
    Peer,
    Reconciliation,
}

/// One hosted removal this window is carrying, and what it still knows about
/// the Profile being removed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct HostedProfileRemoval {
    pub(super) source: HostedProfileRemovalSource,
    /// The Profile's name as it read when the removal was first observed.
    /// `None` when this device never had one for it — the name is not
    /// recoverable later, because the removal is what takes the row away.
    pub(super) name: Option<String>,
}

/// Which Profile a deletion from another device was for, as well as this
/// device can still say when the notice is worded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DeletedProfile<'a> {
    /// The name captured when the removal was observed.
    Named(&'a str),
    /// No name was ever known here, and it was the Profile in use — which is
    /// the one thing left that identifies it.
    InUseWithoutName,
    /// No name was ever known here and it was not the Profile in use. Its
    /// Workspaces in the Trash are all that is left to go by.
    WithoutName,
}

impl<'a> DeletedProfile<'a> {
    fn new(name: Option<&'a str>, was_in_use: bool) -> Self {
        match name.map(str::trim).filter(|name| !name.is_empty()) {
            Some(name) => Self::Named(name),
            None if was_in_use => Self::InUseWithoutName,
            None => Self::WithoutName,
        }
    }
}

/// The lookup order behind [`App::observed_profile_name`], free of the window
/// so it can be tested: the catalog row while it is still there, then the open
/// Profile's own document, which outlives it, and last the name this device
/// remembered while the Profile existed ([`crate::profile_names`]). A blank
/// name is no name, from any of the three.
///
/// **Remembered is consulted last** because the two live sources are current
/// and it is not: it holds what the last catalog listing said, so a rename
/// that has arrived since must win over it. And it is consulted at all because
/// a deletion from another device names no Profile and is heard of only after
/// the row has gone — possibly on a later launch, when neither live source has
/// ever had anything to say about it.
///
/// `None` still has to be reachable: a Profile this device never saw has no
/// name anywhere, and the notice says so rather than inventing one.
fn observed_profile_name_in(
    catalog: &[koru_core::ProfileSummary],
    profile: koru_core::ProfileId,
    open_profile_name: Option<String>,
    remembered_name: Option<String>,
) -> Option<String> {
    fn named(name: Option<String>) -> Option<String> {
        name.filter(|name| !name.trim().is_empty())
    }

    named(
        catalog
            .iter()
            .find(|row| row.id == profile)
            .map(|row| row.name.clone()),
    )
    .or_else(|| named(open_profile_name))
    .or_else(|| named(remembered_name))
}

/// The language the notices are written in: the system's, chosen once before
/// any string is read.
fn notice_lang() -> koru_i18n::Lang {
    koru_i18n::Lang::for_system(koru_window::system_locale::system_locale().as_deref())
}

/// The notice for a Profile another device deleted.
///
/// **An unknown name is a different sentence, never a stand-in name.** The
/// first version of this put `"This Profile"` in typographic quotes where the
/// name goes, so the notice named a Profile nobody has and told the person
/// nothing about which one was gone.
fn profile_deleted_elsewhere_notice(lang: koru_i18n::Lang, profile: DeletedProfile<'_>) -> String {
    match profile {
        DeletedProfile::Named(name) => koru_i18n::fill(
            koru_i18n::t(lang, koru_i18n::Key::ProfileDeletedOnAnotherDevice),
            &[name],
        ),
        DeletedProfile::InUseWithoutName => {
            koru_i18n::t(lang, koru_i18n::Key::ProfileInUseDeletedOnAnotherDevice).to_owned()
        }
        DeletedProfile::WithoutName => koru_i18n::t(
            lang,
            koru_i18n::Key::ProfileWithoutNameDeletedOnAnotherDevice,
        )
        .to_owned(),
    }
}

/// The notice for a deletion from another device that **this** device could
/// not finish cleaning up: what happened, why it stopped, and what finishes
/// it. Before this existed the failure was a line in the log, and the only
/// thing a person saw was the Profile still sitting there.
fn peer_cleanup_stalled_notice(
    lang: koru_i18n::Lang,
    name: Option<&str>,
    failure: CascadeFailure,
) -> String {
    let headline = match name.map(str::trim).filter(|name| !name.is_empty()) {
        Some(name) => koru_i18n::fill(
            koru_i18n::t(lang, koru_i18n::Key::ProfileCleanupStalledNamed),
            &[name],
        ),
        None => koru_i18n::t(lang, koru_i18n::Key::ProfileCleanupStalled).to_owned(),
    };
    // Two bodies because the two failures want opposite advice, exactly as
    // `CascadeFailure` says: one is retried, the other fails the same way in
    // this window every time.
    let body = koru_i18n::t(
        lang,
        match failure {
            CascadeFailure::NotPermitted => koru_i18n::Key::ProfileCleanupStalledNotPermitted,
            CascadeFailure::Unsupported
            | CascadeFailure::Incomplete
            | CascadeFailure::StalePreview => koru_i18n::Key::ProfileCleanupStalledIncomplete,
        },
    );
    format!("{headline}\n\n{body}")
}

/// The boundaries of a hosted removal's local cleanup, in the order the
/// journal requires them.
const CLEANUP_BOUNDARIES: [koru_agent_wire::ProfileCleanupStage; 4] = [
    koru_agent_wire::ProfileCleanupStage::WorkspacesRemoved,
    koru_agent_wire::ProfileCleanupStage::ProfileRemoved,
    koru_agent_wire::ProfileCleanupStage::SettingsCleared,
    koru_agent_wire::ProfileCleanupStage::NavigationSettled,
];

/// A Profile the catalog has already dropped is settled. The destroy grant
/// is only for a Profile that is still here.
///
/// Checking the grant first left a finished peer deletion at
/// `hosted_committed` whenever this window was not vouched. The journal
/// never reached `navigation_settled`, so every launch announced the same
/// deletion and told the person to quit and reopen.
fn settled_without_destroy(
    already_removed: bool,
    may_destroy: bool,
) -> Result<Option<CascadeReady>, CascadeFailure> {
    if already_removed {
        return Ok(Some(CascadeReady::AlreadyRemoved));
    }
    if !may_destroy {
        return Err(CascadeFailure::NotPermitted);
    }
    Ok(None)
}

/// Move every active Workspace owned by one Profile to recoverable Trash.
///
/// The error's detail is not kept: no caller showed it, and the code is what
/// the page needs.
fn cascade_profile_workspaces(
    root: Option<&std::path::Path>,
    profile: koru_core::ProfileId,
    kind: RemovalKind,
) -> Result<CascadeReady, CascadeFailure> {
    let client = cascade_client(root)?;
    let store_profile = koru_store_core::ids::ProfileId::from_uuid(profile.as_uuid());
    let already_removed = verify_removed(&client, store_profile).is_ok();
    // The grant is not asked once the catalog has already dropped the Profile.
    let may_destroy = if already_removed {
        false
    } else {
        client.catalog().may_destroy()
    };
    if let Some(ready) = settled_without_destroy(already_removed, may_destroy)? {
        return Ok(ready);
    }
    let mark = match client.catalog().begin_profile_removal(store_profile, kind) {
        Ok(mark) => mark,
        Err(koru_api_client::WorkspaceError::Api(failure))
            if failure.code == "profile_not_found" =>
        {
            return verify_removed(&client, store_profile).map(|()| CascadeReady::AlreadyRemoved);
        }
        Err(koru_api_client::WorkspaceError::Api(failure)) if failure.status == 404 => {
            return Err(CascadeFailure::Unsupported);
        }
        Err(_) => return Err(CascadeFailure::Incomplete),
    };
    let result = cascade_steps(&client, store_profile, mark.attempt);
    if result.is_err() {
        let _ = client
            .catalog()
            .stop_profile_removal(store_profile, mark.attempt);
    }
    result.map(|()| CascadeReady::Complete(mark.attempt))
}

/// Completion clears the attempt atomically with removing the Profile. A lost
/// reply therefore cannot be recovered by replaying the attempt. Require both
/// authoritative listings before continuing the still-owed settings cleanup.
fn verify_removed(
    client: &koru_api_client::Client,
    profile: koru_store_core::ProfileId,
) -> Result<(), CascadeFailure> {
    let workspaces = client
        .catalog()
        .workspaces()
        .map_err(|_| CascadeFailure::Incomplete)?;
    let profiles = client
        .store()
        .profiles()
        .map_err(|_| CascadeFailure::Incomplete)?;
    removal_absence(
        profiles.iter().any(|row| row.id == profile),
        workspaces
            .iter()
            .any(|row| row.owner == profile && row.deleted_at.is_none()),
    )
}

fn removal_absence(
    profile_present: bool,
    has_retained_workspace: bool,
) -> Result<(), CascadeFailure> {
    if profile_present || has_retained_workspace {
        Err(CascadeFailure::Incomplete)
    } else {
        Ok(())
    }
}

pub(super) fn cascade_client(
    root: Option<&std::path::Path>,
) -> Result<koru_api_client::Client, CascadeFailure> {
    const SCOPES: &[&str] = &[
        "store.read_documents",
        "store.manage_workspaces",
        koru_api_client::WORKSPACE_DESTROY_SCOPE,
    ];
    let segment = koru_workspace::fromstore::segment();
    match root {
        Some(root) => koru_api_client::Client::connect_at_first_party(segment, root, SCOPES),
        None => koru_api_client::Client::connect_first_party(segment, SCOPES),
    }
    .map_err(|_| CascadeFailure::Incomplete)
}

fn cascade_steps(
    client: &koru_api_client::Client,
    store_profile: koru_store_core::ids::ProfileId,
    attempt: RemovalAttemptId,
) -> Result<(), CascadeFailure> {
    let mut workspaces = client
        .catalog()
        .workspaces()
        .map_err(|_| CascadeFailure::Incomplete)?
        .into_iter()
        .filter(|workspace| workspace.owner == store_profile && workspace.deleted_at.is_none())
        .collect::<Vec<_>>();
    workspaces.sort_by_key(|workspace| workspace.id.as_uuid());

    for workspace in workspaces {
        let id = workspace.id.to_storage();
        let confirmation = client
            .catalog()
            .confirmation(&id, koru_api_client::WorkspaceLifecycleAction::SoftDelete)
            .map_err(|_| CascadeFailure::Incomplete)?;
        client
            .catalog()
            .lifecycle_for_removal(&id, &confirmation.confirmation, attempt)
            .map_err(|_| CascadeFailure::Incomplete)?;
    }
    Ok(())
}

impl<H: Host> App<H> {
    /// The Profile's name **while it can still be read**, for a removal that
    /// is only beginning.
    ///
    /// The catalog row is the normal source, and the open Profile's own
    /// document is the one that outlives it: a removal is precisely the thing
    /// that takes the row away, so a name read when the cleanup finishes is
    /// usually missing and — for a deletion that arrived from another device,
    /// where the row is gone before this window hears of it — always missing.
    ///
    /// That is what the third source is for: the names this device remembered
    /// from every catalog listing it ever read, which is the only one of the
    /// three that was written *before* the deletion and therefore the only one
    /// left after a restart. `None` means this device never saw that Profile
    /// at all, and the notice says so rather than inventing a name.
    pub(super) fn observed_profile_name(&self, profile: koru_core::ProfileId) -> Option<String> {
        observed_profile_name_in(
            &self.runtime.profile_catalog,
            profile,
            if self.runtime.profile_id() == profile {
                self.runtime.profile.name()
            } else {
                None
            },
            self.runtime.profile_names.get(profile),
        )
    }

    pub(super) fn start_continue_profile_offline(
        &mut self,
        profile: koru_core::ProfileId,
        expected_identity_id: String,
    ) {
        if !self.profile_offline_in_flight.insert(profile) {
            return;
        }
        let root = self.gateway_root.clone();
        let tx = self.profile_offline_tx.clone();
        let proxy = self.wake_proxy.clone();
        let started = std::thread::Builder::new()
            .name("koru-profile-offline".into())
            .spawn(move || {
                let result = crate::profile_lifecycle_decision::continue_offline(
                    root.as_deref(),
                    profile,
                    &expected_identity_id,
                );
                let _ = tx.send(ProfileOfflineCompletion { profile, result });
                let _ = proxy.send_event(Wake::Profiles);
            });
        if started.is_err() {
            self.profile_offline_in_flight.remove(&profile);
            for pane in self.panes.values_mut() {
                let _ = pane.view.deleted_profile_continue_offline_failed(profile);
            }
            self.invalidate_everywhere();
        }
    }

    fn service_profile_offline(&mut self) {
        while let Ok(completion) = self.profile_offline_rx.try_recv() {
            self.profile_offline_in_flight.remove(&completion.profile);
            let mut changed = false;
            for pane in self.panes.values_mut() {
                changed |= if completion.result.is_ok() {
                    pane.view
                        .deleted_profile_continued_offline(completion.profile)
                } else {
                    pane.view
                        .deleted_profile_continue_offline_failed(completion.profile)
                };
            }
            if completion.result.is_ok() {
                if let Some(profile) = self
                    .runtime
                    .profile_catalog
                    .iter_mut()
                    .find(|row| row.id == completion.profile)
                {
                    profile.account = None;
                }
                self.runtime.request_catalog_refresh();
            }
            if changed {
                self.invalidate_everywhere();
            }
        }
    }

    /// Confirm a vanished open Profile as a shared deletion before the
    /// window settles (root-catalog Plan 2.2, §6.3). One check per Profile
    /// at a time; the answer arrives through
    /// [`Self::service_remote_deletion_checks`].
    pub(super) fn start_remote_deletion_check(&mut self, profile: koru_core::ProfileId) {
        if !self.remote_deletion_checks_in_flight.insert(profile) {
            return;
        }
        let root = self.gateway_root.clone();
        let tx = self.remote_deletion_tx.clone();
        let proxy = self.wake_proxy.clone();
        let started = std::thread::Builder::new()
            .name("koru-profile-remote-deletion".into())
            .spawn(move || {
                let deleted = remote_deletion_confirmed(root.as_deref(), profile);
                let _ = tx.send(RemoteDeletionCheck { profile, deleted });
                let _ = proxy.send_event(Wake::Profiles);
            });
        if started.is_err() {
            self.remote_deletion_checks_in_flight.remove(&profile);
        }
    }

    /// A confirmed shared deletion of the open Profile settles the window
    /// the way a committed local batch does: the Store has already fenced
    /// its writers and trashed its Workspaces, so what remains is this
    /// device's cleanup and the move to another Profile or to
    /// `NeedsProfile`. Nothing is created and nothing is recreated.
    fn service_remote_deletion_checks(&mut self) {
        while let Ok(check) = self.remote_deletion_rx.try_recv() {
            self.remote_deletion_checks_in_flight.remove(&check.profile);
            if !check.deleted {
                continue;
            }
            // Still the open Profile, and still gone: a Profile that came
            // back (a restore raced the check) is left alone.
            if self.runtime.profile_id() != check.profile
                || self
                    .runtime
                    .profile_catalog
                    .iter()
                    .any(|row| row.id == check.profile)
            {
                continue;
            }
            // The catalog row went first — its absence is what started this
            // check — so the name is taken from the Profile's own document,
            // which the guard above has just proven is still the open one.
            let name = self.observed_profile_name(check.profile);
            self.remote_profile_deletions.insert(check.profile, name);
            self.begin_removed_profile_cleanup(check.profile);
        }
    }

    pub(super) fn start_profile_cascade(&mut self, profile: koru_core::ProfileId) {
        if !self.profile_cascades_in_flight.insert(profile) {
            return;
        }
        let root = self.gateway_root.clone();
        let tx = self.profile_cascade_tx.clone();
        let proxy = self.wake_proxy.clone();
        let kind = if self.hosted_profile_removals.contains_key(&profile) {
            RemovalKind::HostedCleanup
        } else {
            RemovalKind::Local
        };
        let started = std::thread::Builder::new()
            .name("koru-profile-cascade".into())
            .spawn(move || {
                let result = cascade_profile_workspaces(root.as_deref(), profile, kind);
                let _ = tx.send(ProfileCascadeCompletion { profile, result });
                let _ = proxy.send_event(Wake::Profiles);
            });
        if started.is_err() {
            self.profile_cascades_in_flight.remove(&profile);
            let mut changed = false;
            for pane in self.panes.values_mut() {
                changed |= pane
                    .view
                    .local_profile_remove_failed(profile, CascadeFailure::Incomplete.code());
            }
            if changed {
                self.invalidate_everywhere();
            }
        }
    }

    /// The shared deletion batch for a Profile the person confirmed over
    /// `preview` (Manage's *Delete profile…*). Off the loop, like the cascade;
    /// its completion takes the cascade's channel and the same cleanup.
    pub(super) fn start_profile_deletion(
        &mut self,
        profile: koru_core::ProfileId,
        preview: koru_api_client::ProfileDeletionPreview,
    ) {
        if !self.profile_cascades_in_flight.insert(profile) {
            return;
        }
        let root = self.gateway_root.clone();
        let tx = self.profile_cascade_tx.clone();
        let proxy = self.wake_proxy.clone();
        let started = std::thread::Builder::new()
            .name("koru-profile-delete".into())
            .spawn(move || {
                let result = delete_profile_batch(root.as_deref(), profile, &preview);
                let _ = tx.send(ProfileCascadeCompletion { profile, result });
                let _ = proxy.send_event(Wake::Profiles);
            });
        if started.is_err() {
            self.profile_cascades_in_flight.remove(&profile);
            let mut changed = false;
            for pane in self.panes.values_mut() {
                changed |= pane
                    .view
                    .local_profile_remove_failed(profile, CascadeFailure::Incomplete.code());
            }
            if changed {
                self.invalidate_everywhere();
            }
        }
    }

    pub(super) fn acknowledge_profile_cleanup(
        &self,
        profile: koru_core::ProfileId,
        stage: koru_agent_wire::ProfileCleanupStage,
    ) {
        self.host.acknowledge_profile_cleanup(profile, stage);
    }

    /// The Agent reports that a trusted device deleted `profile`.
    ///
    /// It is the first this window hears of the deletion, and the last moment
    /// the Profile's name can still be read: the catalog refresh that follows
    /// drops its row, and the notice is worded at the end of a cleanup that
    /// runs after that. So the name is captured here — once. The report is
    /// repeated for as long as the Agent's journal has not recorded the end
    /// of the cleanup, and a later copy must not replace a name with the
    /// nothing that is left to read by then.
    pub(super) fn observe_peer_profile_deletion(&mut self, profile: koru_core::ProfileId) {
        if self.cleaned_hosted_profiles.contains(&profile) {
            // Already cleaned here, and the journal does not know. Tell it
            // again; do not clean, switch or notify again. The last boundary
            // is withheld while this window is still moving off the Profile.
            let settled = !self.hosted_profile_removals.contains_key(&profile);
            for stage in CLEANUP_BOUNDARIES {
                if settled || stage != koru_agent_wire::ProfileCleanupStage::NavigationSettled {
                    self.acknowledge_profile_cleanup(profile, stage);
                }
            }
            return;
        }
        if !self.hosted_profile_removals.contains_key(&profile) {
            let name = self.observed_profile_name(profile);
            self.hosted_profile_removals.insert(
                profile,
                HostedProfileRemoval {
                    source: HostedProfileRemovalSource::Peer,
                    name,
                },
            );
        }
        self.start_profile_cascade(profile);
    }

    /// Say, once per Profile in this window, why a deletion from another
    /// device has not finished here and what finishes it.
    fn explain_stalled_peer_cleanup(
        &mut self,
        profile: koru_core::ProfileId,
        failure: CascadeFailure,
    ) {
        let Some(removal) = self.hosted_profile_removals.get(&profile) else {
            return;
        };
        if removal.source != HostedProfileRemovalSource::Peer
            || !self.stalled_cleanup_notices.insert(profile)
        {
            return;
        }
        let message = peer_cleanup_stalled_notice(notice_lang(), removal.name.as_deref(), failure);
        for pane in self.panes.values_mut() {
            let _ = pane.view.show_notice(message.clone());
            pane.window.request_redraw();
        }
    }

    /// What the Agent's journal answered to each acknowledgement. The name
    /// this device remembered is dropped only once the journal holds the last
    /// boundary: until then the deletion can be announced again, on a later
    /// launch as well, and its notice still has to name the Profile.
    fn service_cleanup_acknowledgements(&mut self) {
        while let Some((raw_profile, stage, result)) =
            self.host.take_profile_cleanup_acknowledgement()
        {
            let Some(profile) = koru_core::ProfileId::parse(&raw_profile) else {
                continue;
            };
            match result {
                Ok(()) if stage == koru_agent_wire::ProfileCleanupStage::NavigationSettled => {
                    self.runtime.profile_names.forget(profile);
                }
                Ok(()) => {}
                Err(code) => tracing::warn!(
                    target: "koru::profiles",
                    code,
                    ?stage,
                    "the Agent did not record a Profile cleanup stage; the deletion will be announced again"
                ),
            }
        }
    }

    pub(super) fn service_profile_cascades(&mut self) {
        while let Ok(completion) = self.profile_cascade_rx.try_recv() {
            match completion.result {
                Ok(CascadeReady::Complete(attempt)) => {
                    self.profile_removal_attempts
                        .insert(completion.profile, attempt);
                    if self
                        .hosted_profile_removals
                        .contains_key(&completion.profile)
                    {
                        self.acknowledge_profile_cleanup(
                            completion.profile,
                            koru_agent_wire::ProfileCleanupStage::WorkspacesRemoved,
                        );
                    }
                    self.host.remove_local_profile(completion.profile, attempt)
                }
                // The batch is committed and the Profile hidden; the Store
                // has already fenced its writers. What remains is this
                // device's own cleanup, then the window settles — onto another
                // Profile, or by relaunching into `NeedsProfile` when none is
                // left (root-catalog §6.3).
                Ok(CascadeReady::AlreadyRemoved | CascadeReady::Deleted) => {
                    self.begin_removed_profile_cleanup(completion.profile);
                }
                Err(failure) => {
                    self.profile_cascades_in_flight.remove(&completion.profile);
                    tracing::warn!(
                        target: "koru::profiles",
                        failure = failure.code(),
                        "a Profile workspace cascade did not finish"
                    );
                    let mut changed = false;
                    for pane in self.panes.values_mut() {
                        changed |= pane
                            .view
                            .local_profile_remove_failed(completion.profile, failure.code());
                    }
                    if changed {
                        self.invalidate_everywhere();
                    }
                    self.explain_stalled_peer_cleanup(completion.profile, failure);
                }
            }
        }
    }

    pub(super) fn service_profile_removals(&mut self, event_loop: &ActiveEventLoop) {
        self.service_profile_offline();
        self.service_remote_deletion_checks();
        self.service_cleanup_acknowledgements();
        while let Some((raw_profile, outcome)) = self.host.take_local_profile_removal() {
            let Some(profile) = koru_core::ProfileId::parse(&raw_profile) else {
                continue;
            };
            let Some(attempt) = self.profile_removal_attempts.remove(&profile) else {
                // A duplicate/late Agent reply owns no current completion.
                continue;
            };
            if outcome.is_err() {
                let root = self.gateway_root.clone();
                let tx = self.profile_cascade_tx.clone();
                let failure_tx = tx.clone();
                let proxy = self.wake_proxy.clone();
                let spawned = std::thread::Builder::new()
                    .name("koru-profile-stop".into())
                    .spawn(move || {
                        let mut result = Err(CascadeFailure::Incomplete);
                        if let Ok(client) = cascade_client(root.as_deref()) {
                            let store_profile =
                                koru_store_core::ProfileId::from_uuid(profile.as_uuid());
                            if verify_removed(&client, store_profile).is_ok() {
                                result = Ok(CascadeReady::AlreadyRemoved);
                            } else {
                                let _ = client
                                    .catalog()
                                    .stop_profile_removal(store_profile, attempt);
                            }
                        }
                        let _ = tx.send(ProfileCascadeCompletion { profile, result });
                        let _ = proxy.send_event(Wake::Profiles);
                    });
                if spawned.is_err() {
                    let _ = failure_tx.send(ProfileCascadeCompletion {
                        profile,
                        result: Err(CascadeFailure::Incomplete),
                    });
                }
                continue;
            }
            self.begin_removed_profile_cleanup(profile);
        }

        while let Ok(completion) = self.profile_removal_rx.try_recv() {
            self.profile_removals_in_flight.remove(&completion.profile);
            if let Err(code) = completion.result {
                let mut changed = false;
                for pane in self.panes.values_mut() {
                    changed |= pane
                        .view
                        .local_profile_remove_failed(completion.profile, &code);
                }
                if changed {
                    self.invalidate_everywhere();
                }
                continue;
            }
            // Cancellation of the asynchronous next-Profile open must not
            // select the just-removed Profile from the previous cached list.
            self.runtime
                .profile_catalog
                .retain(|row| row.id != completion.profile);
            let remaining_workspaces = self
                .runtime
                .catalog_workspaces
                .iter()
                .filter(|workspace| {
                    koru_core::ProfileId::from_uuid(workspace.owner.as_uuid()) != completion.profile
                })
                .map(|workspace| WorkspaceId::from_uuid(workspace.id.as_uuid()))
                .collect::<HashSet<_>>();
            self.runtime
                .settings
                .retain_workspace_state(&remaining_workspaces);
            self.runtime
                .settings
                .profile_mru
                .retain(|profile| *profile != completion.profile);
            // The name was captured when the removal was first observed; the
            // catalog row it came from has been gone since.
            let hosted = self.hosted_profile_removals.get(&completion.profile);
            let hosted_source = hosted.map(|removal| removal.source);
            let hosted_name = hosted.and_then(|removal| removal.name.clone());
            if hosted_source.is_some() {
                self.acknowledge_profile_cleanup(
                    completion.profile,
                    koru_agent_wire::ProfileCleanupStage::SettingsCleared,
                );
            }
            for pane in self.panes.values_mut() {
                let _ = pane.view.local_profile_removed(completion.profile);
            }
            let removed_current = self.runtime.profile_id() == completion.profile;
            let next = profile_after_removal(
                completion.profile,
                &self.runtime.settings.profile_mru,
                self.runtime.profile_catalog.iter().map(|row| row.id),
            );
            self.runtime.request_catalog_refresh();
            self.invalidate_everywhere();
            if removed_current {
                if hosted_source.is_some() {
                    self.deferred_removal_navigation.begin(completion.profile);
                }
                if let Some(next) = next {
                    if let Some(source) = self.primary.or_else(|| self.panes.keys().copied().next())
                    {
                        self.begin_profile_switch_after_removal(source, next, completion.profile);
                    }
                }
            }
            if hosted_source == Some(HostedProfileRemovalSource::Peer) {
                let message = profile_deleted_elsewhere_notice(
                    notice_lang(),
                    DeletedProfile::new(hosted_name.as_deref(), removed_current),
                );
                for pane in self.panes.values_mut() {
                    let _ = if next.is_some() {
                        pane.view.show_notice_open_another_profile(message.clone())
                    } else {
                        pane.view.show_notice(message.clone())
                    };
                    pane.window.request_redraw();
                }
            } else if let Some(observed_name) =
                self.remote_profile_deletions.remove(&completion.profile)
            {
                // A shared deletion that arrived through the root units
                // (Plan 2.2): the Workspaces are in the Trash by the Store's
                // own projection and the batch is restorable from here.
                let message = profile_deleted_elsewhere_notice(
                    notice_lang(),
                    DeletedProfile::new(observed_name.as_deref(), removed_current),
                );
                for pane in self.panes.values_mut() {
                    let _ = if next.is_some() {
                        pane.view.show_notice_open_another_profile(message.clone())
                    } else {
                        pane.view.show_notice(message.clone())
                    };
                    pane.window.request_redraw();
                }
            }
            // Retain the Profile name for any replayed hosted notice until
            // the Agent records the navigation acknowledgement.
            if hosted_source.is_some() {
                self.cleaned_hosted_profiles.insert(completion.profile);
                self.stalled_cleanup_notices.remove(&completion.profile);
            }
            if hosted_source.is_none() {
                self.runtime.profile_names.forget(completion.profile);
            }
            if removed_current && next.is_none() {
                // Relaunch into the empty catalog only after every buffer is settled.
                self.deliberate_exit(event_loop, true);
            }
            if hosted_source.is_some() && !removed_current {
                self.acknowledge_profile_cleanup(
                    completion.profile,
                    koru_agent_wire::ProfileCleanupStage::NavigationSettled,
                );
                self.hosted_profile_removals.remove(&completion.profile);
            }
        }
    }

    pub(super) fn settle_removed_profile_navigation(&mut self, exiting: bool) {
        let Some(profile) = self
            .deferred_removal_navigation
            .complete(self.runtime.profile.id(), exiting)
        else {
            return;
        };
        if self.hosted_profile_removals.contains_key(&profile) {
            self.acknowledge_profile_cleanup(
                profile,
                koru_agent_wire::ProfileCleanupStage::NavigationSettled,
            );
            self.hosted_profile_removals.remove(&profile);
        }
    }

    fn begin_removed_profile_cleanup(&mut self, profile: koru_core::ProfileId) {
        self.profile_removal_attempts.remove(&profile);
        self.profile_cascades_in_flight.remove(&profile);
        if !self.profile_removals_in_flight.insert(profile) {
            return;
        }
        if self.hosted_profile_removals.contains_key(&profile) {
            self.acknowledge_profile_cleanup(
                profile,
                koru_agent_wire::ProfileCleanupStage::WorkspacesRemoved,
            );
            self.acknowledge_profile_cleanup(
                profile,
                koru_agent_wire::ProfileCleanupStage::ProfileRemoved,
            );
        }
        let remaining_workspaces = self
            .runtime
            .catalog_workspaces
            .iter()
            .filter(|workspace| {
                koru_core::ProfileId::from_uuid(workspace.owner.as_uuid()) != profile
            })
            .map(|workspace| WorkspaceId::from_uuid(workspace.id.as_uuid()))
            .collect::<HashSet<_>>();
        let profile_dir = self.runtime.profile_dir.clone();
        let gateway_root = self.gateway_root.clone();
        let tx = self.profile_removal_tx.clone();
        let failure_tx = tx.clone();
        let proxy = self.wake_proxy.clone();
        let started = std::thread::Builder::new()
            .name("koru-profile-cleanup".into())
            .spawn(move || {
                let result = crate::settings::cleanup_removed_profile_state(
                    &profile_dir,
                    gateway_root.as_deref(),
                    profile,
                    &remaining_workspaces,
                )
                .and_then(|()| startup::forget_store_profile(profile))
                .map_err(|error| error.to_string());
                let _ = tx.send(ProfileRemovalCleanup { profile, result });
                let _ = proxy.send_event(Wake::Profiles);
            });
        if let Err(error) = started {
            let _ = failure_tx.send(ProfileRemovalCleanup {
                profile,
                result: Err(error.to_string()),
            });
        }
    }
}

#[cfg(test)]
mod tests;
