// SPDX-License-Identifier: MPL-2.0
//! Closed, effect-free validation for the profile Bot page operations.
//! Upload verification and history reads happen only on an execution lease.
use super::*;
use uuid::Uuid;

enum Edit {
    Restore(HistoryEntryId),
    Add(AddImageRequest),
    Replace(ReplaceImageRequest),
    Version(SaveVersionRequest),
    Note(StoreDocumentId),
}

pub struct PreparedPageEdit {
    description: NativeWriteDescription,
    edit: Edit,
}

impl PreparedPageEdit {
    pub fn parse(tool: &str, arguments: Value) -> Result<Self, ToolError> {
        serde_json::to_writer(ArgumentCounter(0), &arguments)
            .map_err(|_| ToolError::invalid("native arguments exceed bound"))?;
        let invalid = || ToolError::invalid("invalid page edit");
        let (edit, mut semantic) = match tool {
            "restore_document_version" => {
                let request: RestoreRequest =
                    serde_json::from_value(arguments).map_err(|_| invalid())?;
                (
                    Edit::Restore(history(&request.entry_id)?),
                    serde_json::to_value(request).map_err(|_| invalid())?,
                )
            }
            "add_image" => {
                let request: AddImageRequest =
                    serde_json::from_value(arguments).map_err(|_| invalid())?;
                if request.node_id.is_some() || request.upload_id.is_empty() {
                    return Err(invalid());
                }
                image_upload::check_caption(request.caption.as_deref())?;
                parent(&request.parent_id)?;
                request.after_node_id.as_deref().map(node).transpose()?;
                let semantic = serde_json::to_value(&request).map_err(|_| invalid())?;
                (Edit::Add(request), semantic)
            }
            "replace_image" => {
                let request: ReplaceImageRequest =
                    serde_json::from_value(arguments).map_err(|_| invalid())?;
                if request.upload_id.is_empty() {
                    return Err(invalid());
                }
                node(&request.node_id)?;
                image_upload::check_caption(request.caption.as_deref())?;
                let semantic = serde_json::to_value(&request).map_err(|_| invalid())?;
                (Edit::Replace(request), semantic)
            }
            "save_document_version" => {
                let request: SaveVersionRequest =
                    serde_json::from_value(arguments).map_err(|_| invalid())?;
                let semantic = serde_json::to_value(&request).map_err(|_| invalid())?;
                (Edit::Version(request), semantic)
            }
            "ensure_file_note" => {
                let request: FileRequest =
                    serde_json::from_value(arguments).map_err(|_| invalid())?;
                let file = document(&request.file_id)?;
                (
                    Edit::Note(file),
                    json!({"file_id":file,"workspace_id":request.workspace_id}),
                )
            }
            _ => return Err(invalid()),
        };
        let ws = workspace(semantic["workspace_id"].as_str().ok_or_else(invalid)?)?;
        semantic["workspace_id"] = json!(ws);
        let target = if matches!(edit, Edit::Note(_)) {
            None
        } else {
            let id = document(semantic["document_id"].as_str().ok_or_else(invalid)?)?;
            semantic["document_id"] = json!(id);
            Some(id)
        };
        let revision = if matches!(edit, Edit::Version(_) | Edit::Note(_)) {
            None
        } else {
            let base = semantic["base_revision"].as_str().ok_or_else(invalid)?;
            if !base.is_ascii() || base.len() > 131_072 {
                return Err(invalid());
            }
            let expected = strict_version(&unhex(base)?)?;
            let mut entries = expected
                .iter()
                .map(|(peer, counter)| (*peer, *counter))
                .collect::<Vec<_>>();
            entries.sort_unstable();
            semantic["base_revision"] = json!(entries);
            Some(expected.encode())
        };
        normalize_request_uuids(&mut semantic);
        let fingerprint = koru_store_core::checksum(
            &serde_json::to_vec(&(tool, semantic)).map_err(|_| invalid())?,
        );
        Ok(Self {
            description: NativeWriteDescription {
                kind: if target.is_some() {
                    NativeWriteKind::Edited
                } else {
                    NativeWriteKind::Created
                },
                workspace: ws,
                document: target,
                fingerprint,
                expected_revision: revision,
                title: String::new(),
            },
            edit,
        })
    }

    pub fn description(&self) -> &NativeWriteDescription {
        &self.description
    }
    pub fn entry(&self) -> Option<HistoryEntryId> {
        match &self.edit {
            Edit::Restore(id) => Some(*id),
            _ => None,
        }
    }
    pub fn file(&self) -> Option<StoreDocumentId> {
        if let Edit::Note(file) = self.edit {
            Some(file)
        } else {
            None
        }
    }
    pub fn version(&self) -> Option<(Option<String>, Option<String>)> {
        if let Edit::Version(request) = &self.edit {
            Some((request.label.clone(), request.message.clone()))
        } else {
            None
        }
    }
    pub fn upload(&self) -> Option<&str> {
        match &self.edit {
            Edit::Add(request) => Some(&request.upload_id),
            Edit::Replace(request) => Some(&request.upload_id),
            _ => None,
        }
    }

    /// Build one conditional update without access to a Store or a tag table.
    pub fn update(
        &self,
        snapshot: &[u8],
        mark: Uuid,
        target: Option<&[u8]>,
        image: Option<&VerifiedImage>,
    ) -> Result<Option<Vec<u8>>, NativeWriteError> {
        let mut doc = WorkspaceDoc::from_snapshot(snapshot)?;
        let before = doc.version();
        if before
            != strict_version(
                self.description
                    .expected_revision
                    .as_deref()
                    .ok_or_else(conflict)?,
            )?
        {
            return Err(conflict().into());
        }
        match (&self.edit, target, image) {
            (Edit::Restore(_), Some(target), None) => restore_keeping_ids(
                &mut doc,
                target,
                self.description.workspace,
                self.description.document.ok_or_else(conflict)?,
            )?,
            (Edit::Add(request), None, Some(image)) if request.upload_id == image.upload_id => {
                image_upload::write_insert(
                    &mut doc,
                    &mark.to_string(),
                    &request.parent_id,
                    request.after_node_id.as_deref(),
                    image,
                    request.caption.as_deref(),
                )?;
            }
            (Edit::Replace(request), None, Some(image)) if request.upload_id == image.upload_id => {
                let caption = request.caption.as_deref();
                if image_upload::decide_replace(
                    &doc,
                    &request.base_revision,
                    &request.node_id,
                    image,
                    caption,
                )? == image_upload::PlaceDecision::Replay
                {
                    return Ok(None);
                }
                image_upload::write_replace(&mut doc, &request.node_id, image, caption)?;
            }
            _ => return Err(conflict().into()),
        }
        if before == doc.version() {
            return Err(ToolError::invalid("the edit changes no document state").into());
        }
        Ok(Some(doc.export_updates_since(&before)?))
    }
}
