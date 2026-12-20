// SPDX-License-Identifier: MPL-2.0
//! Lazily reuse the loopback MCP upload receiver. Only the opaque grant
//! crosses to the uploader. Its task binding stays here until completion.
use super::*;
use koru_mcp_server::{ImageBlobStore, ToolError, UploadScope};
use koru_store_core::model::Blob;
use std::sync::Arc;

pub(super) struct Listener {
    origin: String,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Listener {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn refused() -> ToolError {
    ToolError {
        code: "permission_denied".into(),
        message: "This upload has no current task grant.".into(),
        details: None,
    }
}

struct Denied;
impl ImageBlobStore for Denied {
    fn put_image(&self, _: &str, _: Vec<u8>, _: &str, _: Option<&str>) -> Result<Blob, ToolError> {
        Err(refused())
    }
}

struct Upload {
    engine: Engine,
    request: workspace::Request,
    authority: koru_ai_server::NativeStoreAuthority,
    store: StoreWorkerClient,
}

fn resolve(
    resolver: &dyn Resolver,
    request: &workspace::Request,
) -> Result<(ReadAuthority, UploadScope), Error> {
    let call = request.call()?;
    let resolved = resolver.resolve(&request.secret, request.binding, &call)?;
    if call.tool() != "create_image_upload" || !resolved.task.is_some_and(Task::wide) {
        return Err(Error::NotAllowed);
    }
    let principal = format!("bots:{}:{}", resolved.bot, resolved.thread);
    let tenant = resolved.scope.clone();
    let authority = read_authority(resolved)?.target(&call)?;
    Ok((
        authority,
        UploadScope {
            workspace_id: authority.workspace.to_storage(),
            tenant,
            principal,
        },
    ))
}

/// PUT can arrive long after the request for a grant. Check this
/// particular caller and turn against the same placement again.
pub(super) fn check_writer(
    resolver: &dyn Resolver,
    request: &workspace::Request,
    authority: &koru_ai_server::NativeStoreAuthority,
    workspace: &str,
) -> Result<(), ToolError> {
    let (current, scope) = resolve(resolver, request).map_err(|_| refused())?;
    if workspace != scope.workspace_id
        || current.owner != authority.owner_scope
        || current.workspace != authority.workspace
        || current
            .directed
            .map(|(home, task)| (home, WorkspaceId::from_uuid(task.workspace)))
            != authority.directed
    {
        return Err(refused());
    }
    Ok(())
}

impl ImageBlobStore for Upload {
    fn put_image(
        &self,
        workspace: &str,
        bytes: Vec<u8>,
        mime: &str,
        filename: Option<&str>,
    ) -> Result<Blob, ToolError> {
        check_writer(&self.engine, &self.request, &self.authority, workspace)?;
        self.authority
            .put_image(self.store.clone(), bytes, mime, filename)
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    workspace_id: Option<WorkspaceId>,
    name: Option<String>,
}

impl Boundary {
    fn upload_origin(&self) -> Result<String, Error> {
        let mut server = self
            .upload_server
            .lock()
            .map_err(|_| Error::EngineUnavailable)?;
        if let Some(listener) = server.as_ref() {
            return Ok(listener.origin.clone());
        }
        tokio::runtime::Handle::try_current().map_err(|_| Error::EngineUnavailable)?;
        let listener = koru_mcp_server::bind_loopback().map_err(|_| Error::EngineUnavailable)?;
        let (address, task) = koru_mcp_server::spawn_owned_upload_server(
            listener,
            self.uploads.clone(),
            Arc::new(Denied),
        )
        .map_err(|_| Error::EngineUnavailable)?;
        let origin = format!("http://{address}");
        *server = Some(Listener {
            task,
            origin: origin.clone(),
        });
        Ok(origin)
    }

    pub(super) fn create_upload(&self, request: workspace::Request) -> Result<Value, Error> {
        self.upload_with(request, &self.engine, |request, authority| {
            Ok((
                self.upload_origin()?,
                Arc::new(Upload {
                    engine: self.engine.clone(),
                    request,
                    authority,
                    store: self.store.clone(),
                }),
            ))
        })
    }

    pub(super) fn upload_with(
        &self,
        request: workspace::Request,
        resolver: &dyn Resolver,
        receiver: impl FnOnce(
            workspace::Request,
            koru_ai_server::NativeStoreAuthority,
        ) -> Result<(String, Arc<dyn ImageBlobStore>), Error>,
    ) -> Result<Value, Error> {
        let (identity, scope) = resolve(resolver, &request)?;
        let grant = self.store_authority(identity)?;
        let input: Input =
            serde_json::from_slice(&request.arguments).map_err(|_| Error::InvalidRequest)?;
        if input.workspace_id.is_some_and(|w| w != identity.workspace) {
            return Err(Error::NotAllowed);
        }
        let (origin, writer) = receiver(request, grant)?;
        let token = self
            .uploads
            .create_with_writer(
                scope,
                input.name,
                koru_store_core::Timestamp::now().millis(),
                Some(writer),
            )
            .map_err(native_error)?;
        Ok(koru_mcp_server::grant_json(&token, &origin))
    }
}
