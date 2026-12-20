// SPDX-License-Identifier: MPL-2.0
//! Fault-inject the private worker link. The uploader, checked image
//! derivatives, attachment routing, startup Sweep and purge use Memory.
use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use koru_ai_core::bots::{BotCommand, BotRequestId};
use koru_bots_engine::{
    attachments::{Command as Control, PublishedArtifact, Record, Reply},
    authority::{Binding, Call, Resolution, Secret},
    messages::Turn,
};
use serde_json::json;

const PNG: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";

#[derive(Default)]
struct Link {
    orphan: Option<ChatAttachmentId>,
    published: Option<(PublishedArtifact, Record)>,
}

#[tokio::test]
async fn publish_checked_picture_lost_before_and_after_binding_sweep_open_and_purge() {
    let mut f = Fixture::new();
    let bot = creation(f.gateway.window_command(form(&f)).unwrap())
        .bot
        .unwrap();
    let thread = bot.main_chat.as_uuid();
    let binding = Binding {
        id: Uuid::new_v4(),
        turn: Turn {
            id: Uuid::new_v4(),
            generation: 1,
            worker: Uuid::new_v4(),
            session: Uuid::new_v4(),
        },
    };
    let resolved = Resolution {
        task: None,
        scope: f.store.owner.user_scope.to_storage(),
        bot: bot.id.as_uuid(),
        thread,
        binding,
        captured_grant: json!({}),
        current_grant: json!({}),
    };
    let request_id = Uuid::new_v4();
    let args = json!({"request_id":request_id,"file_name":"../result.png","mime_type":"image/png","bytes":PNG});
    let native = f.gateway.attachments.clone();
    let link = Arc::new(Mutex::new(Link::default()));
    let carrier = link.clone();
    f.gateway.attachments = Arc::new(move |request| {
        let mut state = carrier.lock().unwrap();
        match &request.command {
            Control::ProbeArtifact(p) => {
                assert_eq!(p.binding, binding);
                assert_eq!(p.request_id, request_id);
                assert_eq!(p.record.thread, thread);
                let a = &p.record.attachment;
                assert_eq!(a.kind, koru_ai_core::AttachmentKind::Image);
                assert_eq!(a.file_name, "result.png");
                assert_eq!(a.dimensions, Some((1, 1)));
                let bytes = STANDARD.decode(PNG).unwrap();
                assert_eq!(a.byte_count, bytes.len() as u64);
                assert_eq!(
                    p.record.content_blake3,
                    blake3::hash(&bytes).to_hex().to_string()
                );
                Ok(Reply::Artifact(
                    state.published.as_ref().map(|(receipt, _)| *receipt),
                ))
            }
            Control::PublishArtifact(p) => {
                let id = p.record.attachment.id;
                if state.orphan.is_none() {
                    state.orphan = Some(id);
                } else {
                    assert!(
                        state.published.is_none(),
                        "receipt replay must not write again"
                    );
                    let mut record = p.record.clone();
                    record.attachment.message_id =
                        Some(koru_ai_core::MessageId::from_uuid(Uuid::new_v4()));
                    record.attachment.ordinal = Some(0);
                    state.published = Some((
                        PublishedArtifact {
                            artifact_id: Uuid::new_v4(),
                            attachment_id: id.as_uuid(),
                        },
                        record,
                    ));
                }
                Err(Error::EngineUnavailable)
            }
            Control::Collect { id, .. }
                if state
                    .published
                    .as_ref()
                    .is_some_and(|(r, _)| r.attachment_id == *id) =>
            {
                Ok(Reply::Collect(false))
            }
            Control::ReadArtifact { thread: target, id } if thread == *target => Ok(Reply::Record(
                state
                    .published
                    .as_ref()
                    .filter(|(r, _)| r.attachment_id == *id)
                    .map(|(_, rec)| rec.clone()),
            )),
            _ => native(request),
        }
    });
    let publish = |identity: Resolution, input: &serde_json::Value| {
        let call = Call::parse(
            Uuid::new_v4(),
            "publish_artifact".into(),
            &serde_json::to_vec(input).unwrap(),
        )
        .unwrap();
        f.gateway
            .publish_artifact(Secret::parse("f".repeat(64)).unwrap(), identity, &call)
    };
    let mut denied = resolved.clone();
    denied.scope = Uuid::new_v4().to_string();
    assert_eq!(publish(denied, &args).unwrap_err(), Error::NotAllowed);
    for (field, value) in [
        ("mime_type", "text/plain"),
        ("bytes", "broken!"),
        ("bytes", "WA=="),
        ("path", "ignored"),
    ] {
        let mut bad = args.clone();
        bad[field] = json!(value);
        assert_eq!(
            publish(resolved.clone(), &bad).unwrap_err(),
            Error::InvalidRequest
        );
    }
    for _ in 0..2 {
        assert_eq!(
            publish(resolved.clone(), &args).unwrap_err(),
            Error::EngineUnavailable
        );
    }
    let (orphan, receipt, accepted) = {
        let state = link.lock().unwrap();
        let (receipt, record) = state.published.as_ref().unwrap();
        (state.orphan.unwrap(), *receipt, record.attachment.id)
    };
    assert_eq!(publish(resolved, &args).unwrap(), json!(receipt));
    let root = f
        .gateway
        .root
        .join("bots/attachments")
        .join(thread.to_string());
    let exists = |id: ChatAttachmentId| {
        f.gateway
            .files
            .canonical(&root.join(id.to_storage()))
            .is_ok()
    };
    assert!(exists(orphan) && exists(accepted));
    assert_eq!(f.gateway.files.entries(&root).unwrap().count(), 2);
    f.gateway
        .recover_attachment_files(koru_ai_core::Timestamp::now().millis(), || false)
        .unwrap();
    assert!(!exists(orphan) && exists(accepted));
    let response = run(&f, bot.main_chat, Operation::ReadArtifact(accepted))
        .unwrap()
        .unwrap();
    assert_eq!(response.headers()["content-type"], "image/png");
    let bytes = axum::body::to_bytes(response.into_body(), 1024)
        .await
        .unwrap();
    assert_eq!(bytes.as_ref(), STANDARD.decode(PNG).unwrap());
    assert_eq!(
        run(&f, bot.main_chat, Operation::ReadArtifact(orphan)).unwrap_err(),
        Error::NotAllowed
    );
    f.gateway
        .window_command(BotCommand::Trash {
            request_id: BotRequestId::from_uuid(Uuid::new_v4()),
            bot_id: bot.id,
            expected_revision: 1,
        })
        .unwrap();
    assert!(exists(accepted));
    f.gateway
        .window_command(BotCommand::DeleteBotForever {
            request_id: BotRequestId::from_uuid(Uuid::new_v4()),
            bot_id: bot.id,
            deleted_by: None,
        })
        .unwrap();
    assert!(!exists(accepted));
}
