// SPDX-License-Identifier: MPL-2.0

//! A fixed local `store_state` value, serialized by the existing Store lock.
//! No directory inspection or file access occurs in this module. Reconciliation
//! is lazy so a corrupt registry cannot block native workspace purge.

use super::*;
use crate::directory_roots::{
    AddDirectoryRoot, DirectoryRoots, DirectoryRootsSnapshot, RemoveDirectoryRoot, RootLifecycle,
    SetDirectoryRootAccess,
};

const KEY: &str = "directory_roots.registry.v1";

impl<C: Catalog, B: Backend> Store<C, B> {
    /// Current device-local bindings, reconciled against durable lifecycle.
    pub fn directory_roots(&mut self) -> Result<DirectoryRootsSnapshot> {
        let mut registry = DirectoryRoots::load(self.catalog.state(KEY)?.as_deref())?;
        let before = registry.clone();
        let snapshot = registry.reconcile(|workspace| self.directory_root_lifecycle(workspace))?;
        if registry != before {
            self.catalog.set_state(KEY, &registry.encode()?)?;
        }
        Ok(snapshot)
    }

    pub fn add_directory_root(
        &mut self,
        request: AddDirectoryRoot,
    ) -> Result<DirectoryRootsSnapshot> {
        let mut registry = DirectoryRoots::load(self.catalog.state(KEY)?.as_deref())?;
        let snapshot = registry.reconcile(|workspace| self.directory_root_lifecycle(workspace))?;
        if self.directory_root_lifecycle(request.root.workspace)? != RootLifecycle::Active {
            return Err(Error::bare(Code::DirectoryRootUnavailable));
        }
        registry.add(request, &snapshot)?;
        let snapshot = registry.reconcile(|workspace| self.directory_root_lifecycle(workspace))?;
        self.catalog.set_state(KEY, &registry.encode()?)?;
        Ok(snapshot)
    }

    /// Detach metadata only. No files or directories are deleted.
    pub fn remove_directory_root(
        &mut self,
        request: RemoveDirectoryRoot,
    ) -> Result<DirectoryRootsSnapshot> {
        let mut registry = DirectoryRoots::load(self.catalog.state(KEY)?.as_deref())?;
        registry.reconcile(|workspace| self.directory_root_lifecycle(workspace))?;
        registry.remove(request)?;
        let snapshot = registry.reconcile(|workspace| self.directory_root_lifecycle(workspace))?;
        self.catalog.set_state(KEY, &registry.encode()?)?;
        Ok(snapshot)
    }

    /// Change what Bots and agents may do in one attached folder. Metadata
    /// only: nothing on disk is read or changed.
    pub fn set_directory_root_access(
        &mut self,
        request: SetDirectoryRootAccess,
    ) -> Result<DirectoryRootsSnapshot> {
        let mut registry = DirectoryRoots::load(self.catalog.state(KEY)?.as_deref())?;
        registry.reconcile(|workspace| self.directory_root_lifecycle(workspace))?;
        registry.set_access(request)?;
        let snapshot = registry.reconcile(|workspace| self.directory_root_lifecycle(workspace))?;
        self.catalog.set_state(KEY, &registry.encode()?)?;
        Ok(snapshot)
    }

    fn directory_root_lifecycle(&self, workspace: WorkspaceId) -> Result<RootLifecycle> {
        // Purge intent is already authoritative even if physical deletion has
        // not finished. A read failure propagates; it never means Gone.
        let unit = self.effective_workspace_unit(workspace)?;
        if unit.as_ref().is_some_and(|unit| !unit.purged().is_empty()) {
            return Ok(RootLifecycle::Gone);
        }
        let Some(row) = self.catalog.workspace(workspace)? else {
            return Ok(RootLifecycle::Gone);
        };
        let deleted = unit
            .as_ref()
            .map_or(row.deleted_at.is_some(), |unit| unit.is_deleted());
        if deleted {
            return Ok(RootLifecycle::Dormant);
        }
        if row.archived {
            return Ok(RootLifecycle::Unavailable);
        }
        let profile = match self.root_placement(workspace)? {
            Some(placement) => placement.profile,
            None => Some(row.owner),
        };
        let Some(profile) = profile else {
            return Ok(RootLifecycle::Unavailable);
        };
        if self.catalog.profile(profile)?.is_none() || self.profile_is_holder(profile)? {
            return Ok(RootLifecycle::Unavailable);
        }
        if self
            .effective_profile_unit(profile)?
            .is_some_and(|unit| unit.is_deleted() || !unit.purged().is_empty())
        {
            return Ok(RootLifecycle::Unavailable);
        }
        Ok(RootLifecycle::Active)
    }
}
