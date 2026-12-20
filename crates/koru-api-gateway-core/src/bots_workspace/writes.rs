// SPDX-License-Identifier: MPL-2.0
use super::*;
use koru_bots_engine::operations::{
    self, Admission, DirectedEdit, Outcome, PageEdit, Record, State,
    control::{Caller, Command, Reply},
};
use koru_delegate_core::{NativeResultKind, NativeResultReference};
use koru_mcp_server::native::{
    NativeStoreIdentity, NativeWriteDescription, NativeWriteError, NativeWriteEvidence,
    NativeWriteKind, PreparedPageEdit,
};
use koru_store_core::NativeEffectKind;

impl Engine {
    pub(super) fn operation(&self, command: Command) -> Result<Reply, Error> {
        match worker::request(
            &self.endpoint,
            self.authority.expose(),
            worker::Command::Operation(command),
        )? {
            worker::Reply::Operation(Reply::Refused(error)) | worker::Reply::Refused(error) => {
                Err(error)
            }
            worker::Reply::Operation(reply) => Ok(reply),
            _ => Err(Error::EngineUnavailable),
        }
    }
}

pub(super) fn prepared(
    description: &NativeWriteDescription,
) -> Result<operations::Prepared, Error> {
    let hash = description.fingerprint.as_bytes();
    if hash.len() != 64 {
        return Err(Error::InvalidRequest);
    }
    let mut fingerprint = [0; 32];
    for (byte, pair) in fingerprint.iter_mut().zip(hash.chunks_exact(2)) {
        let hex = std::str::from_utf8(pair).map_err(|_| Error::InvalidRequest)?;
        *byte = u8::from_str_radix(hex, 16).map_err(|_| Error::InvalidRequest)?;
    }
    Ok(operations::Prepared {
        directed: None,
        tags: Vec::new(),
        kind: match description.kind {
            NativeWriteKind::Created => NativeEffectKind::CreateDocument,
            NativeWriteKind::Edited => NativeEffectKind::EditDocument,
        },
        workspace: description.workspace,
        document: description.document,
        fingerprint,
        expected_revision: description.expected_revision.clone(),
        title: description.title.clone(),
    })
}
pub(super) fn identity(record: &Record) -> NativeStoreIdentity {
    NativeStoreIdentity {
        candidate: record.store.document,
        scope: record.store.scope.clone(),
        request_key: record.store.request_key.to_string(),
    }
}
pub(super) fn outcome(record: &Record, evidence: NativeWriteEvidence) -> Outcome {
    let reference = NativeResultReference {
        operation_id: record.key.operation,
        workspace: evidence.workspace,
        document: evidence.document,
        version: evidence.version,
        title: evidence.title,
        confirmed_at_ms: evidence.confirmed_at_ms,
        kind: match evidence.kind {
            NativeWriteKind::Created => NativeResultKind::CreatedPage,
            NativeWriteKind::Edited => NativeResultKind::EditedPage,
        },
        version_id: evidence.version_id,
    };
    let mut result = serde_json::json!({"status":"applied","operation_id":record.key.operation,"reference":reference,
        "disposition":{"changed":evidence.changed,"document_kind":evidence.document_kind}});
    if let Some(d) = record.prepared.directed {
        let mark = record.key.mark(d.edit);
        match d.edit {
            PageEdit::FullPage => {}
            PageEdit::Restore => result["label"] = serde_json::json!(mark),
            PageEdit::AddImage => result["node_id"] = serde_json::json!(mark),
            PageEdit::SaveVersion => {
                result["entry_id"] = serde_json::json!(evidence.marker);
                result["marker_key"] = serde_json::json!(mark);
            }
            PageEdit::ReplaceImage => result["already_so"] = (!evidence.changed).into(),
            PageEdit::FileNote(_) => {
                result["note_id"] = serde_json::json!(evidence.document);
                result["created"] = evidence.changed.into();
            }
        }
    }
    Outcome::Applied {
        evidence: reference,
        result,
    }
}

impl Boundary {
    pub(super) fn write(&self, request: workspace::Request) -> Result<Value, Error> {
        self.write_with(request, &self.engine, |command| {
            self.engine.operation(command)
        })
    }
    fn write_with(
        &self,
        request: workspace::Request,
        resolver: &dyn Resolver,
        mut control: impl FnMut(Command) -> Result<Reply, Error>,
    ) -> Result<Value, Error> {
        let call = request.call()?;
        let resolved = resolver.resolve(&request.secret, request.binding, &call)?;
        let (scope, bot, thread) = (resolved.scope.clone(), resolved.bot, resolved.thread);
        let authority = read_authority(resolved)?.target(&call)?;

        let profile = !koru_mcp_server::native::NATIVE_WRITE_TOOLS.contains(&call.tool());
        if profile && !authority.directed.is_some_and(|(_, task)| task.wide()) {
            return Err(Error::NotAllowed);
        }
        let mut arguments = call.arguments().clone();
        if authority.directed.is_some() && arguments.get("workspace_id").is_none() {
            arguments["workspace_id"] = serde_json::json!(authority.workspace);
        }
        let operation = arguments
            .as_object_mut()
            .and_then(|a| a.remove("operation_id"))
            .and_then(|v| v.as_str().and_then(|s| Uuid::parse_str(s).ok()))
            .ok_or(Error::InvalidRequest)?;
        let caller = Caller {
            secret: request.secret,
            binding: request.binding,
            descriptor: call.descriptor().clone(),
        };
        let wide = authority.directed.is_some_and(|(_, task)| task.wide());
        if !wide
            && ["operations", "initial_operations"].into_iter().any(|key| {
                arguments[key].as_array().is_some_and(|ops| {
                    ops.iter().any(|op| {
                        matches!(op["op"].as_str(), Some("add_tag" | "remove_tag"))
                            || matches!(
                                op["op"].as_str(),
                                Some("set_attribute" | "clear_attribute")
                            ) && op["key"] == "koru.tag"
                    })
                })
            })
        {
            return Err(Error::NotAllowed);
        }
        let (mut native, page, mut prepared) = if profile {
            let page = PreparedPageEdit::parse(call.tool(), arguments).map_err(native_error)?;
            let intent = prepared(page.description())?;
            (None, Some(page), intent)
        } else {
            let native = koru_mcp_server::native::PreparedNativeWrite::parse_for_bot(
                call.tool(),
                arguments,
                wide,
            )
            .map_err(native_error)?;
            let intent = prepared(native.description())?;
            (Some(native), None, intent)
        };
        let grant = match self.store_authority(authority) {
            Ok(grant) => grant,
            Err(error) => {
                // No Record or Acquire when the target cannot be read. A
                // still-authorized task can learn its prior status only.
                let key = operations::Key {
                    scope,
                    bot,
                    thread,
                    operation,
                };
                let Ok(Reply::Record(prior)) = control(Command::Get {
                    caller,
                    key: key.clone(),
                }) else {
                    return Err(error);
                };
                if prior.key != key || prior.state != State::Applied {
                    return Err(error);
                }
                prepared.directed = prior.prepared.directed;
                prepared.tags = prior.prepared.tags.clone();
                if !prior.prepared.same(&prepared) {
                    return Err(Error::OperationConflict);
                }
                return Ok(unchecked(operation));
            }
        };
        if let Some(page) = &page {
            let (home, request) = grant.directed.ok_or(Error::NotAllowed)?;
            prepared.directed = Some(DirectedEdit {
                edit: match call.tool() {
                    "restore_document_version" => PageEdit::Restore,
                    "add_image" => PageEdit::AddImage,
                    "replace_image" => PageEdit::ReplaceImage,
                    "save_document_version" => PageEdit::SaveVersion,
                    "ensure_file_note" => {
                        PageEdit::FileNote(page.file().ok_or(Error::InvalidRequest)?)
                    }
                    _ => return Err(Error::NotAllowed),
                },
                home,
                request,
                profile: grant.expected_profile,
            });
        }
        if prepared.workspace != authority.workspace {
            return Err(Error::NotAllowed);
        }
        if let Some(native) = native.as_mut().filter(|n| n.full_form()) {
            let (home, request) = grant.directed.ok_or(Error::NotAllowed)?;
            prepared.directed = Some(DirectedEdit {
                edit: PageEdit::FullPage,
                home,
                request,
                profile: grant.expected_profile,
            });
            if native.has_tags() {
                // The existing record wins even after a change to the tag
                // table. Only a fresh id gets a name lookup before Record.
                let key = operations::Key {
                    scope,
                    bot,
                    thread,
                    operation,
                };
                let prior = match control(Command::Get {
                    caller: caller.clone(),
                    key: key.clone(),
                }) {
                    Ok(Reply::Record(prior)) if prior.key == key => {
                        prepared.tags = prior.prepared.tags.clone();
                        if !prior.prepared.same(&prepared) {
                            return Err(Error::OperationConflict);
                        }
                        Some(prior)
                    }
                    Err(Error::InvalidRequest) => None,
                    Err(error) => return Err(error),
                    _ => return Err(Error::EngineUnavailable),
                };
                let backend =
                    koru_ai_server::native_store_backend(self.store.clone(), grant.clone());
                prepared.tags = match native.bind_existing_tags(
                    &backend,
                    prior.as_ref().map(|r| r.prepared.tags.as_slice()),
                ) {
                    Ok(tags) => tags,
                    Err(e) if e.code == "tag_not_found" => {
                        return Ok(
                            serde_json::json!({"status":"refused","operation_id":operation,"code":e.code,"message":e.message,"details":e.details}),
                        );
                    }
                    Err(e) => return Err(native_error(e)),
                };
            }
        }
        let record = dispatch(
            self.incarnation,
            caller.clone(),
            operation,
            prepared,
            &mut control,
            |record| {
                if let Some(native) = native {
                    return koru_ai_server::native_page_store_backend(
                        self.store.clone(),
                        grant.clone(),
                        record.prepared.tags.clone(),
                    )
                    .execute_native_write(&native, identity(record));
                }
                let page = page.expect("validated directed edit");
                let d = record.prepared.directed.expect("same immutable intent");
                let image = page
                    .upload()
                    .map(|id| {
                        self.uploads.verified(
                            &upload_scope(&record.key, authority.workspace),
                            id,
                            koru_store_core::Timestamp::now().millis(),
                        )
                    })
                    .transpose()?;
                koru_ai_server::apply_page_edit(
                    self.store.clone(),
                    grant,
                    record.store.clone(),
                    &page,
                    record.key.mark(d.edit),
                    image.as_ref(),
                )
            },
        )?;
        // Returning retained page metadata is a fresh resource use even after
        // a successful write. Reports themselves did not confer that authority.
        let Reply::Record(current) = control(Command::Get {
            caller,
            key: record.key.clone(),
        })?
        else {
            return Err(Error::EngineUnavailable);
        };
        if current.state != State::Applied {
            return result(current);
        }
        let image = current
            .prepared
            .directed
            .filter(|d| d.edit == PageEdit::AddImage)
            .map(|d| current.key.mark(d.edit));
        let note = matches!(
            current.prepared.directed.map(|d| d.edit),
            Some(PageEdit::FileNote(_))
        );
        let Some(Outcome::Applied { evidence, .. }) = &current.outcome else {
            return Err(Error::StorageUnavailable);
        };
        let document = evidence.document;
        let mut value = result(current)?;
        let Ok(authority) = self.store_authority(authority) else {
            return Ok(unchecked(operation));
        };
        match koru_ai_server::page_present(self.store.clone(), authority, document, image, note) {
            Ok(true) => {}
            Ok(false) => value["present"] = false.into(),
            Err(_) => return Ok(unchecked(operation)),
        }
        Ok(value)
    }
}

fn unchecked(operation: Uuid) -> Value {
    serde_json::json!({"status":"applied","operation_id":operation,"presence":"could_not_check"})
}

fn upload_scope(key: &operations::Key, workspace: WorkspaceId) -> koru_mcp_server::UploadScope {
    koru_mcp_server::UploadScope {
        tenant: key.scope.clone(),
        principal: format!("bots:{}:{}", key.bot, key.thread),
        workspace_id: workspace.to_storage(),
    }
}

fn result(record: Record) -> Result<Value, Error> {
    match record.outcome {
        Some(Outcome::Applied { result, .. }) => Ok(result),
        Some(Outcome::Refused { stable_code }) => Ok(
            serde_json::json!({"status":"refused","operation_id":record.key.operation,"phase":"before_dispatch","code":stable_code}),
        ),
        None => Ok(
            serde_json::json!({"status":if record.state==State::Unresolved {"unresolved"} else {"pending"},"operation_id":record.key.operation}),
        ),
    }
}

/// One synchronous request owns the dispatch path. An IPC failure drops its
/// reply reader before C1 is sent; no callback/future remains able to consume
/// a delayed Execute. There is exactly one call of the native effect closure.
fn dispatch(
    boundary: Uuid,
    caller: Caller,
    operation: Uuid,
    prepared: operations::Prepared,
    mut control: impl FnMut(Command) -> Result<Reply, Error>,
    apply: impl FnOnce(&Record) -> Result<NativeWriteEvidence, NativeWriteError>,
) -> Result<Record, Error> {
    let Reply::Record(record) = control(Command::Record {
        boundary,
        command: Uuid::new_v4(),
        caller: caller.clone(),
        operation,
        prepared: prepared.clone(),
    })?
    else {
        return Err(Error::EngineUnavailable);
    };
    let acquire_command = Uuid::new_v4();
    let admission = control(Command::Acquire {
        boundary,
        command: acquire_command,
        caller,
        key: record.key.clone(),
        fingerprint: prepared.fingerprint,
    });
    let admitted = match admission {
        Ok(Reply::Admission(Admission::Execute(record))) => record,
        Ok(Reply::Admission(Admission::Pending(record) | Admission::Terminal(record))) => {
            return Ok(record);
        }
        Err(Error::EngineUnavailable) => {
            // The synchronous reader has returned and been dropped. From here
            // the dispatch closure is unreachable, even if Execute was sent.
            let _ = control(Command::ExecuteNotReceived {
                boundary,
                command: Uuid::new_v4(),
                key: record.key,
                acquire_command,
            });
            return Err(Error::RecoveryPending);
        }
        Err(error) => return Err(error),
        _ => return Err(Error::EngineUnavailable),
    };
    let lease = admitted.lease.as_ref().ok_or(Error::LeaseMismatch)?.clone();
    // Recheck the exact semantic request against the consumed lease. An IPC
    // adapter bug must not dispatch different content under a valid lease.
    if admitted.key != record.key
        || !admitted.prepared.same(&prepared)
        || lease.boundary != boundary
        || lease.acquire_command != acquire_command
    {
        return Err(Error::OperationConflict);
    }
    let report = match apply(&admitted) {
        Ok(evidence) => outcome(&admitted, evidence),
        Err(NativeWriteError::Refused(error)) => Outcome::Refused {
            stable_code: error.code,
        },
        Err(NativeWriteError::Unconfirmed(_)) => {
            let _ = control(Command::Recover {
                boundary,
                key: admitted.key.clone(),
                lease,
            });
            return Err(Error::RecoveryPending);
        }
    };
    match control(Command::Report {
        boundary,
        command: Uuid::new_v4(),
        key: admitted.key.clone(),
        lease,
        outcome: report,
    }) {
        Ok(Reply::Record(record)) => Ok(record),
        Err(error) => Err(error),
        _ => Err(Error::EngineUnavailable),
    }
}

#[cfg(test)]
mod tests;
