// SPDX-License-Identifier: MPL-2.0
//! Publication uses the same validation and atomic byte store as an upload.
//! The engine sees only a private authenticated call and checked metadata.
use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use koru_ai_core::attachments::MAX_ATTACHMENT_BYTES;
use koru_bots_engine::{
    attachments::ArtifactPublication,
    authority::{Call, Resolution, Secret},
};

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Arguments {
    request_id: Uuid,
    file_name: String,
    mime_type: String,
    bytes: String,
}

impl Gateway {
    pub(crate) fn publish_artifact(
        &self,
        secret: Secret,
        resolved: Resolution,
        call: &Call,
    ) -> Result<Value, Error> {
        if call.tool() != "publish_artifact"
            || self
                .authority
                .owner()
                .map_err(authority_error)?
                .user_scope
                .to_storage()
                != resolved.scope
        {
            return Err(Error::NotAllowed);
        }
        let args: Arguments =
            serde_json::from_value(call.arguments().clone()).map_err(|_| Error::InvalidRequest)?;
        if args.request_id.is_nil()
            || args.bytes.len() as u64 > MAX_ATTACHMENT_BYTES.div_ceil(3) * 4
        {
            return Err(Error::InvalidRequest);
        }
        let bytes = STANDARD
            .decode(args.bytes)
            .map_err(|_| Error::InvalidRequest)?;
        // check_attachment sanitizes the leaf, checks type against bytes,
        // decodes pictures under the upload limits and computes BLAKE3.
        let checked = koru_ai_server::check_attachment(
            ChatId::from_uuid(resolved.thread),
            ChatAttachmentId::from_uuid(Uuid::new_v4()),
            &args.file_name,
            AttachmentSource::Drop,
            &bytes,
        )
        .map_err(|_| Error::InvalidRequest)?;
        if !checked
            .record
            .attachment
            .media_type
            .eq_ignore_ascii_case(&args.mime_type)
        {
            return Err(Error::InvalidRequest);
        }
        let mut publication = ArtifactPublication {
            secret,
            binding: resolved.binding,
            descriptor: call.descriptor().clone(),
            request_id: args.request_id,
            record: files::record(&checked),
        };
        let send = |command| self.attachment_call(&resolved.scope, command);
        let published = match send(Control::ProbeArtifact(publication.clone()))? {
            Reply::Artifact(Some(prior)) => prior,
            Reply::Artifact(None) => {
                publication.record =
                    files::publish(self.files.as_ref(), &self.root, &checked, &bytes)?;
                // An uncertain result may already be bound. Only a Sweep
                // tombstone can authorize removal of an unbound directory.
                match send(Control::PublishArtifact(publication))? {
                    Reply::Artifact(Some(receipt)) => receipt,
                    _ => return Err(Error::EngineUnavailable),
                }
            }
            _ => return Err(Error::EngineUnavailable),
        };
        serde_json::to_value(published).map_err(|_| Error::EngineUnavailable)
    }
}
