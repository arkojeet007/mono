// SPDX-License-Identifier: MPL-2.0
//! Extra vocabulary for wide calls. Neither stage has a way to persist a
//! system document. The semantic hash always names the original request.
use super::*;
use uuid::Uuid;

pub(super) fn create(mut arguments: Value, full: bool) -> Result<CreateDocumentRequest, ToolError> {
    let invalid = || ToolError::invalid("invalid create arguments");
    if !full {
        return serde_json::from_value(arguments).map_err(|_| invalid());
    }
    let seed = arguments
        .as_object_mut()
        .ok_or_else(invalid)?
        .remove("initial_operations");
    let mut request: CreateDocumentRequest =
        serde_json::from_value(arguments).map_err(|_| invalid())?;
    if let Some(seed) = seed.filter(|s| !s.is_null()) {
        let Value::Array(items) = seed else {
            return Err(invalid());
        };
        let mut operations = Vec::with_capacity(items.len());
        for item in items {
            let operation = if matches!(item["op"].as_str(), Some("add_tag" | "remove_tag")) {
                let remove = item["op"] == "remove_tag";
                match serde_json::from_value::<EditOperation>(item).map_err(|_| invalid())? {
                    EditOperation::AddTag {
                        node_id,
                        expected,
                        tag,
                        tag_id,
                    }
                    | EditOperation::RemoveTag {
                        node_id,
                        expected,
                        tag,
                        tag_id,
                    } => InitialOperation::BotTag {
                        node_id,
                        expected,
                        tag,
                        tag_id,
                        remove,
                    },
                    _ => return Err(invalid()),
                }
            } else {
                serde_json::from_value(item).map_err(|_| invalid())?
            };
            operations.push(operation);
        }
        request.initial_operations = Some(operations);
    }
    Ok(request)
}

impl PreparedNativeWrite {
    pub fn full_form(&self) -> bool {
        match &self.request {
            Request::Create(request) => {
                request.parent_document_id.is_some()
                    || request
                        .initial_operations
                        .as_ref()
                        .is_some_and(|ops| ops.iter().any(|op| !initial_allowed(op)))
            }
            Request::Edit(request) => request.operations.iter().any(|op| !edit_allowed(op)),
            _ => false,
        }
    }
    pub fn has_tags(&self) -> bool {
        match &self.request {
            Request::Create(request) => request.initial_operations.as_ref().is_some_and(|ops| {
                ops.iter()
                    .any(|op| matches!(op, InitialOperation::BotTag { .. }))
            }),
            Request::Edit(request) => request.operations.iter().any(|op| {
                matches!(
                    op,
                    EditOperation::AddTag { .. } | EditOperation::RemoveTag { .. }
                ) || matches!(op, EditOperation::SetAttribute { key, .. } if key==koru_core::attributes::KEY_TAG)
            }),
            _ => false,
        }
    }

    /// Resolve a fresh request against existing records, or rebind the ids
    /// retained with the existing intent. Never re-interpret a replay by name.
    pub fn bind_existing_tags(
        &mut self,
        backend: &LocalBackend,
        prior: Option<&[Uuid]>,
    ) -> Result<Vec<Uuid>, ToolError> {
        let mut tags = Vec::new();
        if !self.has_tags() {
            return Ok(tags);
        }
        let live = if prior.is_none() {
            backend
                .system_document(self.description.workspace, false, None)?
                .map(|s| s.doc.tags())
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let mut bind =
            |name: &mut Option<String>, id: &mut Option<String>| -> Result<(), ToolError> {
                let asked = TagSpec::read("tag", name.as_ref(), id.as_ref())?;
                let resolved = match prior {
                    Some(bound) => TagId::from_uuid(*bound.get(tags.len()).ok_or_else(conflict)?),
                    None => {
                        let found = match asked {
                            TagSpec::Named(raw) => {
                                let key = koru_core::tags::fold_key(raw);
                                live.iter().find(|entry| entry.fold_key() == key)
                            }
                            TagSpec::Id(id) => live.iter().find(|entry| entry.id == id),
                        };
                        found
                            .ok_or_else(|| ToolError {
                                code: "tag_not_found".into(),
                                message: "The tag does not exist in this workspace.".into(),
                                details: Some(json!({"tag":name.as_deref().or(id.as_deref())})),
                            })?
                            .id
                    }
                };
                *name = None;
                *id = Some(resolved.to_storage());
                tags.push(resolved.as_uuid());
                Ok(())
            };
        match &mut self.request {
            Request::Create(request) => {
                for op in request.initial_operations.iter_mut().flatten() {
                    if let InitialOperation::BotTag { tag, tag_id, .. } = op {
                        bind(tag, tag_id)?;
                    }
                }
            }
            Request::Edit(request) => {
                for op in &mut request.operations {
                    match op {
                        EditOperation::AddTag { tag, tag_id, .. }
                        | EditOperation::RemoveTag { tag, tag_id, .. } => bind(tag, tag_id)?,
                        // A generic attribute write may also spell a tag UUID.
                        EditOperation::SetAttribute { key, value, .. }
                            if key == koru_core::attributes::KEY_TAG =>
                        {
                            let AttributeValue::Text { value } = value else {
                                return Err(ToolError::invalid("koru.tag needs a tag id"));
                            };
                            let mut tag_id = Some(std::mem::take(value));
                            bind(&mut None, &mut tag_id)?;
                            *value = tag_id.ok_or_else(conflict)?;
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
        if prior.is_some_and(|ids| ids.len() != tags.len()) {
            return Err(conflict());
        }
        Ok(tags)
    }

    pub(super) fn inline(
        &self,
        backend: &LocalBackend,
        ws: StoreWorkspaceId,
    ) -> Result<InlineContext, ToolError> {
        if !self.full_form() {
            return backend.native_context(ws);
        }
        let mut context = backend.inline_context(ws)?;
        if let Request::Edit(request) = &self.request {
            let required = AttrRequests::read(&request.operations)?;
            if !required.tags.is_empty() {
                return Err(ToolError::invalid("unbound tag name"));
            }
            if !required.keys.is_empty() {
                let system = backend
                    .system_document(ws, false, None)?
                    .ok_or_else(|| AttrContext::unknown(required.keys[0]))?;
                for def in system.doc.definitions() {
                    context.attrs.definitions.insert(def.key.clone(), def);
                }
            }
        }
        Ok(context)
    }
}

/// Initial operations are inlined in the schema. Reuse the two edit
/// branches rather than maintaining another contract for naming a tag.
pub(super) fn add_seed_tags(schema: &mut Value) {
    fn branches(value: &mut Value) -> Option<&mut Vec<Value>> {
        match value {
            Value::Array(items) => items.iter_mut().find_map(branches),
            Value::Object(map) => {
                if map
                    .get("oneOf")
                    .and_then(Value::as_array)
                    .is_some_and(|items| {
                        items
                            .iter()
                            .any(|item| item["properties"]["op"]["const"] == "insert")
                    })
                {
                    return map.get_mut("oneOf")?.as_array_mut();
                }
                map.values_mut().find_map(branches)
            }
            _ => None,
        }
    }
    let mut edit =
        serde_json::to_value(schemars::schema_for!(EditDocumentRequest)).expect("edit schema");
    let tags = branches(&mut edit)
        .expect("edit operations")
        .iter()
        .filter(|item| {
            matches!(
                item["properties"]["op"]["const"].as_str(),
                Some("add_tag" | "remove_tag")
            )
        });
    branches(schema)
        .expect("seed operations")
        .extend(tags.cloned());
}
