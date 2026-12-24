// SPDX-License-Identifier: MPL-2.0

//! Blocking first-party local file operations. Call off the window thread.
use crate::Client;
pub use koru_api_wire::directory_roots::*;
use koru_store_client::http::RetryPolicy;
pub use koru_store_client::http::{PublicError, PublicFailure};

pub struct DirectoryRootsClient<'a> {
    client: &'a Client,
}
impl Client {
    pub fn directory_roots(&self) -> DirectoryRootsClient<'_> {
        DirectoryRootsClient { client: self }
    }
}
impl DirectoryRootsClient<'_> {
    pub fn inspect_entry(
        &self,
        target: &DirectoryTarget,
    ) -> Result<DirectoryEntryInfo, PublicError> {
        self.client.store().post_public_json(
            "/v1/directory-roots/inspect-entry",
            target,
            RetryPolicy::Safe,
        )
    }
    pub fn create_entry(
        &self,
        request: &CreateDirectoryEntry,
    ) -> Result<DirectoryEntryInfo, PublicError> {
        self.client.store().post_public_json(
            "/v1/directory-roots/create-entry",
            request,
            RetryPolicy::AuthenticationOnly,
        )
    }
    pub fn rename_entry(
        &self,
        request: &RenameDirectoryEntry,
    ) -> Result<DirectoryRenameResult, PublicError> {
        self.client.store().post_public_json(
            "/v1/directory-roots/rename-entry",
            request,
            RetryPolicy::AuthenticationOnly,
        )
    }
    /// Move the reviewed item to the operating system's Recycle Bin. Never
    /// repeated on its own: a second call could move a different item.
    pub fn recycle_entry(
        &self,
        request: &RecycleDirectoryEntry,
    ) -> Result<DirectoryRecycleResult, PublicError> {
        self.client.store().post_public_json(
            "/v1/directory-roots/recycle-entry",
            request,
            RetryPolicy::AuthenticationOnly,
        )
    }
    pub fn search(&self, query: &DirectorySearchQuery) -> Result<DirectorySearchPage, PublicError> {
        self.client
            .store()
            .post_public_json("/v1/directory-roots/search", query, RetryPolicy::Safe)
    }
    pub fn refresh(
        &self,
        request: &RefreshDirectories,
    ) -> Result<Vec<DirectoryIndexStatus>, PublicError> {
        self.client.store().post_public_json(
            "/v1/directory-roots/refresh",
            request,
            RetryPolicy::AuthenticationOnly,
        )
    }
    pub fn index_stats(
        &self,
        request: &RefreshDirectories,
    ) -> Result<DirectoryIndexStats, PublicError> {
        self.client.store().post_public_json(
            "/v1/directory-roots/index-stats",
            request,
            RetryPolicy::Safe,
        )
    }
    /// Background focus check; unavailable placeholders are never read.
    pub fn check_file(&self, target: &DirectoryTarget) -> Result<DirectoryFile, PublicError> {
        self.client.store().post_public_json(
            "/v1/directory-roots/check-file",
            target,
            RetryPolicy::Safe,
        )
    }
    pub fn save_file(
        &self,
        request: &SaveDirectoryFile,
    ) -> Result<DirectoryWriteResult, PublicError> {
        self.client.store().post_public_json(
            "/v1/directory-roots/save-file",
            request,
            RetryPolicy::AuthenticationOnly,
        )
    }
    pub fn copy_file(
        &self,
        request: &CopyDirectoryFile,
    ) -> Result<DirectoryWriteResult, PublicError> {
        self.client.store().post_public_json(
            "/v1/directory-roots/copy-file",
            request,
            RetryPolicy::AuthenticationOnly,
        )
    }
    pub fn external_path(&self, target: &DirectoryTarget) -> Result<DirectoryPath, PublicError> {
        self.client.store().post_public_json(
            "/v1/directory-roots/external-path",
            target,
            RetryPolicy::Safe,
        )
    }
    pub fn list(&self) -> Result<DirectoryRootsSnapshot, PublicError> {
        self.client.store().get_public_json("/v1/directory-roots")
    }
    pub fn attach(&self, request: &AttachDirectory) -> Result<DirectoryRootsSnapshot, PublicError> {
        self.client.store().post_public_json(
            "/v1/directory-roots",
            request,
            RetryPolicy::AuthenticationOnly,
        )
    }
    pub fn remove(
        &self,
        request: &RemoveDirectoryRoot,
    ) -> Result<DirectoryRootsSnapshot, PublicError> {
        self.client.store().post_public_json(
            "/v1/directory-roots/remove",
            request,
            RetryPolicy::AuthenticationOnly,
        )
    }
    /// What Bots and agents may do in one attached folder. Asking for the
    /// access it already has changes nothing, so a repeat is safe.
    pub fn set_access(
        &self,
        request: &SetDirectoryRootAccess,
    ) -> Result<DirectoryRootsSnapshot, PublicError> {
        self.client.store().post_public_json(
            "/v1/directory-roots/access",
            request,
            RetryPolicy::Safe,
        )
    }
    pub fn resolve(&self, request: &ResolveDirectory) -> Result<ResolvedDirectory, PublicError> {
        self.client.store().post_public_json(
            "/v1/directory-roots/resolve",
            request,
            RetryPolicy::Safe,
        )
    }
    pub fn entries(&self, target: &DirectoryTarget) -> Result<DirectoryListing, PublicError> {
        self.client.store().post_public_json(
            "/v1/directory-roots/entries",
            target,
            RetryPolicy::Safe,
        )
    }
    pub fn read_file(&self, target: &DirectoryTarget) -> Result<DirectoryFile, PublicError> {
        self.client.store().post_public_json(
            "/v1/directory-roots/read-file",
            target,
            RetryPolicy::Safe,
        )
    }
}

/// Lossless recovery candidates from a failed operation. Display text is never
/// an address; callers keep these typed paths alongside the unsaved buffer.
pub fn recovery_paths(error: &PublicError) -> Vec<DirectoryPath> {
    match error {
        PublicError::Failure(failure) => failure
            .body
            .as_ref()
            .and_then(|body| body.get("recovery_paths"))
            .and_then(|paths| serde_json::from_value(paths.clone()).ok())
            .unwrap_or_default(),
        PublicError::Transport(_) => Vec::new(),
    }
}
