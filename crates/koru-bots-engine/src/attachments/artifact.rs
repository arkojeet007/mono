// SPDX-License-Identifier: MPL-2.0
//! A tool call can lose its reply after bytes or metadata have landed.
//! Probe before writing a fresh folder. Recheck both lease and receipt
//! during binding so concurrent publication, Stop and Sweep are serialized.
use super::*;
use crate::authority::{self, Binding, Descriptor, Secret};
use crate::messages::receipts;

#[derive(Clone, Serialize, Deserialize)]
pub struct ArtifactPublication {
    pub secret: Secret,
    pub binding: Binding,
    pub descriptor: Descriptor,
    pub request_id: Uuid,
    pub record: Record,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublishedArtifact {
    pub artifact_id: Uuid,
    pub attachment_id: Uuid,
}

pub(super) fn publish(
    db: &mut Database,
    who: &Person,
    publication: ArtifactPublication,
    commit: bool,
) -> Result<Option<PublishedArtifact>, Error> {
    let ArtifactPublication {
        secret,
        binding,
        descriptor,
        request_id,
        mut record,
    } = publication;
    if request_id.is_nil() || descriptor.tool() != "publish_artifact" {
        return Err(Error::InvalidRequest);
    }
    record.validate()?;
    let a = &mut record.attachment;
    if a.source != AttachmentSource::Drop || a.origin.is_some() {
        return Err(Error::InvalidRequest);
    }

    let tx = db.connection.transaction()?;
    let resolution = authority::calls::resolve_on(&tx, &secret, binding.id, &descriptor)?;
    let bot = resolution.bot;
    let thread = resolution.thread;
    if resolution.binding != binding || resolution.scope != who.owner || thread != record.thread {
        return Err(Error::NotAllowed);
    }
    messages::authorize_thread(&tx, who, thread)?;
    let kind = a.kind.as_token();
    let digest = receipts::digest(
        "publish-artifact",
        &(&a.file_name, &record.content_blake3, a.byte_count, kind),
    )?;
    let sender = format!("artifact:{bot}:{thread}");
    let prior = receipts::find(&tx, &sender, request_id, &digest)?;
    if prior.is_some() || !commit {
        return Ok(prior);
    }

    let evidence = Uuid::new_v4();
    let artifact_id = Uuid::new_v4();
    let attachment_id = a.id.as_uuid();
    let now = a.created_at.millis();
    let byte_count = a.byte_count;
    a.message_id = Some(MessageId::from_uuid(evidence));
    a.ordinal = Some(0);
    let content = messages::Content {
        body: String::new(),
        attachments: vec![serde_json::to_value(&*a).map_err(|_| Error::InvalidRequest)?],
        references: vec![serde_json::json!({
            "notice":"artifact_published","turn":binding.turn.id,"artifact":artifact_id,
            "attachment":attachment_id,"file_name":a.file_name,"kind":kind
        })],
        in_reply_to: None,
        deadline_ms: None,
        reply_to: messages::ReplyTo::Thread,
    };
    tx.execute(
        "INSERT INTO messages(id,thread,sequence,sender,kind,payload,state,accepted_at_ms)
         VALUES (?1,?2,?3,?4,'setup_note',?5,'published',?6)",
        params![
            evidence.to_string(),
            thread.to_string(),
            messages::next_sequence(&tx, thread)?,
            bot.to_string(),
            encode(&content)?,
            now
        ],
    )?;
    // Never replace a Sweep tombstone. A fresh attempt can publish a new
    // attachment id for the same request if this transaction rolls back.
    tx.execute(
        "INSERT INTO attachments(id,thread,record,message,ordinal,removed) VALUES (?1,?2,?3,?4,0,0)",
        params![attachment_id.to_string(),thread.to_string(),encode(&record)?,evidence.to_string()],
    )?;
    if tx.execute(
        "INSERT INTO thread_artifacts(id,thread,owner,bot,bot_name_snapshot,kind,stable_key,
             attachment_id,evidence_message_id,title_snapshot,mime_type,content_blake3,byte_count,
             created_at_ms,updated_at_ms)
         SELECT ?1,?2,b.owner,b.id,b.name,?3,?4,?5,?6,?7,?8,?9,?10,?11,?11
         FROM bots b WHERE b.id=?12 AND b.owner=?13",
        params![
            artifact_id.to_string(),
            thread.to_string(),
            kind,
            format!("att:{attachment_id}"),
            attachment_id.to_string(),
            evidence.to_string(),
            record.attachment.file_name,
            record.attachment.media_type,
            record.content_blake3,
            byte_count,
            now,
            bot.to_string(),
            who.owner
        ],
    )? != 1
    {
        return Err(Error::NotAllowed);
    }
    let result = PublishedArtifact {
        artifact_id,
        attachment_id,
    };
    receipts::save(&tx, &sender, request_id, &digest, &result, now)?;
    tx.commit()?;
    tracing::info!(target:"koru_bots::assign",%bot,%thread,%artifact_id,byte_count,"published artifact");
    Ok(Some(result))
}

pub(super) fn read(c: &Connection, who: &Person, thread: Uuid, id: Uuid) -> Result<Record, Error> {
    messages::authorize_thread(c, who, thread)?;
    let bound:bool=c.query_row(
        "SELECT EXISTS (
           SELECT 1 FROM thread_artifacts t
           JOIN attachments a ON a.id=t.attachment_id AND a.thread=t.thread AND a.message=t.evidence_message_id
           JOIN messages m ON m.thread=t.thread AND m.id=a.message
           WHERE t.thread=?1 AND t.owner=?2 AND t.stable_key=?3 AND t.attachment_id=?4
             AND t.kind IN ('file','image') AND a.ordinal=0 AND a.removed=0
             AND m.kind='setup_note' AND m.state='published'
             AND json_extract(CAST(m.payload AS TEXT),'$.references[0].notice')='artifact_published'
             AND json_extract(CAST(m.payload AS TEXT),'$.references[0].artifact')=t.id
        )",
        params![thread.to_string(),who.owner,format!("att:{id}"),id.to_string()], |row|row.get(0)
    )?;
    if !bound {
        return Err(Error::NotAllowed);
    }
    load(c, thread, id)?.ok_or(Error::NotAllowed)
}
