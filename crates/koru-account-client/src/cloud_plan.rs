// SPDX-License-Identifier: MPL-2.0

//! Single bounded reads, called only on the account worker. A caller that
//! paginates must restart on `usage_revision_changed`, never combine epochs.
use super::*;
use koru_account_wire::cloud_plan::{
    CloudPlanResponseV1, CloudPlanResponseV2, CloudUsageWorkspacesQueryV1,
    CloudUsageWorkspacesResponseV1, ReadUuid,
    documents::{CloudUsageDocumentsQueryV1, CloudUsageDocumentsResponseV1},
};

impl AccountClient {
    /// One page of the exact retained incarnation, never a global DocumentId
    /// lookup. These facts do not grant content editing or cleanup permission.
    pub fn cloud_usage_documents(
        &self,
        authorization: &AccountAuthorization<'_>,
        workspace: ReadUuid,
        query: &CloudUsageDocumentsQueryV1,
    ) -> Result<CloudUsageDocumentsResponseV1, ClientError> {
        query.validate().map_err(|_| ClientError::InvalidRequest)?;
        let route = route_by_id(RouteId::ReadCloudUsageDocuments);
        let mut path = format!(
            "{}?incarnation_id={}&limit={}",
            route
                .path
                .replace("{workspace_id}", &workspace.0.to_string()),
            query.incarnation_id.0,
            query.limit.unwrap_or(100)
        );
        if let Some(cursor) = &query.cursor {
            path.push_str("&cursor=");
            path.push_str(cursor);
        }
        let page: CloudUsageDocumentsResponseV1 = self.execute(
            RouteId::ReadCloudUsageDocuments,
            vec![],
            Some(authorization),
            false,
            Some(path),
        )?;
        if page.workspace_id != workspace
            || page.incarnation_id != query.incarnation_id
            || page.items.len() > usize::from(query.limit.unwrap_or(100))
            || (page.next_cursor.is_some() && page.next_cursor == query.cursor)
        {
            return Err(ClientError::InvalidResponse);
        }
        Ok(page)
    }

    pub fn cloud_plan(
        &self,
        authorization: &AccountAuthorization<'_>,
    ) -> Result<CloudPlanResponseV1, ClientError> {
        self.cloud_plan_cancelable(authorization, &|| false)
    }

    /// Uses the bounded account transport; cancellation before and after the
    /// request prevents an obsolete result entering a native surface.
    pub fn cloud_plan_cancelable(
        &self,
        authorization: &AccountAuthorization<'_>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<CloudPlanResponseV1, ClientError> {
        if cancelled() {
            return Err(ClientError::Transport(TransportError::Timeout));
        }
        let response = self.execute(
            RouteId::ReadCloudPlan,
            vec![],
            Some(authorization),
            false,
            None,
        )?;
        if cancelled() {
            return Err(ClientError::Transport(TransportError::Timeout));
        }
        Ok(response)
    }

    /// The plan with Koru Free's assistant count (`cloud-plan-v2`), or the
    /// frozen V1 read when an older server does not serve v2 (404). The
    /// caller then shows Free's count as unavailable, never as 0.
    pub fn cloud_plan_read_cancelable(
        &self,
        authorization: &AccountAuthorization<'_>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<CloudPlanRead, ClientError> {
        if cancelled() {
            return Err(ClientError::Transport(TransportError::Timeout));
        }
        match self.execute::<CloudPlanResponseV2>(
            RouteId::ReadCloudPlanV2,
            vec![],
            Some(authorization),
            false,
            None,
        ) {
            Ok(plan) if cancelled() => {
                drop(plan);
                Err(ClientError::Transport(TransportError::Timeout))
            }
            Ok(plan) => Ok(CloudPlanRead::V2(plan)),
            Err(
                ClientError::Api { status: 404, .. } | ClientError::ApiWithoutCode { status: 404 },
            ) => self
                .cloud_plan_cancelable(authorization, cancelled)
                .map(CloudPlanRead::V1),
            Err(error) => Err(error),
        }
    }

    pub fn cloud_usage_workspaces(
        &self,
        authorization: &AccountAuthorization<'_>,
        query: &CloudUsageWorkspacesQueryV1,
    ) -> Result<CloudUsageWorkspacesResponseV1, ClientError> {
        query.validate().map_err(|_| ClientError::InvalidRequest)?;
        let mut path = format!(
            "{}?limit={}",
            route_by_id(RouteId::ReadCloudUsageWorkspaces).path,
            query.limit.unwrap_or(100)
        );
        if let Some(cursor) = &query.cursor {
            path.push_str("&cursor=");
            path.push_str(cursor);
        }
        let page: CloudUsageWorkspacesResponseV1 = self.execute(
            RouteId::ReadCloudUsageWorkspaces,
            vec![],
            Some(authorization),
            false,
            Some(path),
        )?;
        if page.items.len() > usize::from(query.limit.unwrap_or(100))
            || (page.next_cursor.is_some() && page.next_cursor == query.cursor)
        {
            return Err(ClientError::InvalidResponse);
        }
        Ok(page)
    }
}

/// One plan read: v2 from a current server, V1 from an older one.
#[derive(Clone, Debug)]
pub enum CloudPlanRead {
    V2(CloudPlanResponseV2),
    V1(CloudPlanResponseV1),
}

impl CloudPlanRead {
    /// The answer exactly as the server sent it, for a reader that decodes
    /// either version itself.
    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        match self {
            Self::V2(plan) => serde_json::to_string(plan),
            Self::V1(plan) => serde_json::to_string(plan),
        }
    }
}
