// SPDX-License-Identifier: MPL-2.0
//! The three other single-target writes under the same interruption schedule.
use super::*;
const TOOLS: [&str; 3] = ["replace_image", "save_document_version", "ensure_file_note"];

impl Case {
    pub(super) fn named(tool: &str) -> Self {
        let mut c = Case::new(tool == "restore_document_version");
        let ws = c.local.ws;
        let page = c.local.page;
        let args = match tool {
            "replace_image" => {
                let mut id = None;
                c.edit(|doc| {
                    id = Some(
                        doc.insert(
                            Parent::Node(c.root),
                            Node::image(
                                koru_core::BlobHash("a".repeat(64)),
                                "image/png",
                                Some(2),
                                Some(2),
                            )
                            .unwrap(),
                        )
                        .unwrap(),
                    );
                });
                json!({"workspace_id":ws,"document_id":page,"operation_id":c.operation,
                      "node_id":id.unwrap().to_storage(),"base_revision":revision(&c.snapshot()),
                      "upload_id":c.request["arguments"]["upload_id"]})
            }
            "save_document_version" => {
                json!({"workspace_id":ws,"document_id":page,"operation_id":c.operation,"label":"Checkpoint"})
            }
            "ensure_file_note" => {
                let file = c
                    .memory
                    .with_store(|s| {
                        s.create_document(ws, "Report.pdf", "file", None, None, Timestamp::now())
                            .unwrap()
                            .0
                    })
                    .unwrap();
                json!({"workspace_id":ws,"file_id":file,"operation_id":c.operation})
            }
            "add_image" | "restore_document_version" => return c,
            _ => unreachable!(),
        };
        c.request = json!({"name":tool,"arguments":args});
        c
    }
    fn file(&self) -> DocumentId {
        serde_json::from_value(self.request["arguments"]["file_id"].clone()).unwrap()
    }
    fn assert_no_change_note(&self) {
        let session = self.local.session.lock().unwrap();
        assert_eq!(
            session
                .notes()
                .iter()
                .filter(|n| n["notice"] == "operation_no_page" && n["changed"] == false)
                .count(),
            1
        );
    }
    fn old_note(&self) -> DocumentId {
        self.memory
            .with_store(|s| {
                s.ensure_file_note(self.local.ws, self.file(), Timestamp::from_millis(1))
                    .unwrap()
                    .id
            })
            .unwrap()
    }
}

#[test]
fn four_stops_for_every_new_write_retry_through_the_door() {
    for tool in TOOLS {
        for restart in [false, true] {
            for stop in [Stop::Record, Stop::Lease, Stop::Write, Stop::Report] {
                let mut c = Case::named(tool);
                assert_eq!(
                    c.run(stop).err(),
                    Some(Error::StorageUnavailable),
                    "{tool} {restart} {stop:?}"
                );
                let prior = c.record();
                assert_eq!(
                    prior.state,
                    match stop {
                        Stop::Record => State::Recorded,
                        Stop::Report => State::Applied,
                        _ => State::Leased,
                    }
                );
                let applied = matches!(stop, Stop::Write | Stop::Report);
                assert_eq!(c.count(), usize::from(applied));
                if matches!(stop, Stop::Lease | Stop::Write) {
                    assert_eq!(c.run(Stop::None).unwrap()["status"], "pending");
                    if restart {
                        c.interrupt();
                    }
                    c.recover();
                }
                if stop == Stop::Lease || (stop == Stop::Write && tool == "replace_image") {
                    c.acknowledge();
                    assert_eq!(c.count(), usize::from(applied));
                    assert!(
                        c.local
                            .session
                            .lock()
                            .unwrap()
                            .notes()
                            .iter()
                            .all(|n| n["notice"] != "operation_applied")
                    );
                    if applied {
                        // The image matches, but no one can prove this request changed it.
                        c.publish(0);
                        continue;
                    }
                    c.new_id();
                } else if restart {
                    c.reopen();
                }
                let result = c.run(Stop::None).unwrap();
                assert_eq!(result["status"], "applied", "{tool}: {result}");
                let record = c.record();
                assert_eq!(record.state, State::Applied);
                if let Some(Outcome::Applied { result: lost, .. }) = prior.outcome {
                    assert_eq!(result, lost);
                }
                match tool {
                    "ensure_file_note" => {
                        assert_eq!(result["created"], true);
                        assert_eq!(
                            result["note_id"],
                            json!(record.key.mark(PageEdit::FileNote(c.file())))
                        );
                    }
                    "save_document_version" => {
                        assert!(result["entry_id"].is_string());
                        assert_eq!(
                            result["marker_key"],
                            json!(record.key.mark(PageEdit::SaveVersion))
                        );
                    }
                    _ => assert_eq!(result["already_so"], false),
                }
                assert_eq!(c.run(Stop::None).unwrap(), result);
                assert_eq!(c.count(), 1);
                c.publish(1);
            }
        }
    }
}

#[test]
fn other_writes_bind_intent_and_new_ids_observe_the_current_state() {
    for tool in TOOLS {
        for restart in [false, true] {
            let mut c = Case::named(tool);
            let answer = c.run(Stop::None).unwrap();
            if restart {
                c.reopen();
            }
            let original = c.request.clone();
            match tool {
                "replace_image" => c.request["arguments"]["caption"] = "Different".into(),
                "save_document_version" => c.request["arguments"]["message"] = "Different".into(),
                _ => c.request["arguments"]["file_id"] = json!(Uuid::new_v4()),
            }
            assert_eq!(c.run(Stop::None).err(), Some(Error::OperationConflict));
            c.request = original;
            assert_eq!(c.run(Stop::None).unwrap(), answer);
            c.new_id();
            match tool {
                "replace_image" => {
                    c.request["arguments"]["caption"] = "Updated".into();
                    let stale = c.run(Stop::None).unwrap();
                    assert_eq!(stale["code"], "revision_conflict");
                    assert_eq!(c.run(Stop::None).unwrap(), stale);
                    c.new_id();
                    c.request["arguments"]["base_revision"] = json!(revision(&c.snapshot()));
                    assert_eq!(c.run(Stop::None).unwrap()["already_so"], false);
                }
                "save_document_version" => {
                    c.edit(|doc| {
                        doc.insert(Parent::Node(c.root), Node::paragraph("Later").unwrap())
                            .unwrap();
                    });
                    let second = c.run(Stop::None).unwrap();
                    assert_ne!(second["entry_id"], answer["entry_id"]);
                    assert_ne!(
                        second["reference"]["version"],
                        answer["reference"]["version"]
                    );
                }
                _ => {
                    let second = c.run(Stop::None).unwrap();
                    assert_eq!(second["note_id"], answer["note_id"]);
                    assert_eq!(second["created"], false);
                    assert_eq!(c.run(Stop::None).unwrap(), second);
                    c.assert_no_change_note();
                    assert_eq!(c.count(), 1);
                    c.publish(1);
                    continue;
                }
            }
            assert_eq!(c.count(), 2);
            c.publish(2);
        }
        let c = Case::named(tool);
        assert_eq!(c.run(Stop::Revoke).unwrap()["status"], "refused");
        assert_eq!(c.count(), 0);
    }
}

#[test]
fn older_note_and_matching_picture_cannot_claim_credit() {
    for restart in [false, true] {
        for tool in ["ensure_file_note", "replace_image"] {
            for stop in [Stop::Lease, Stop::Write, Stop::Report] {
                let mut c = Case::named(tool);
                if tool == "ensure_file_note" {
                    c.old_note();
                } else {
                    let key = {
                        let s = c.local.session.lock().unwrap();
                        Key {
                            scope: s.person.owner.clone(),
                            bot: s.worker.bot,
                            thread: s.thread,
                            operation: c.operation,
                        }
                    };
                    let image = c
                        .local
                        .boundary
                        .uploads
                        .verified(
                            &upload_scope(&key, c.local.ws),
                            c.request["arguments"]["upload_id"].as_str().unwrap(),
                            Timestamp::now().millis(),
                        )
                        .unwrap();
                    let id = Uuid::parse_str(c.request["arguments"]["node_id"].as_str().unwrap())
                        .unwrap();
                    c.edit(|doc| {
                        doc.replace_image_bytes(
                            NodeId::from_uuid(id),
                            koru_core::BlobHash(image.hash),
                            &image.mime,
                            image.width,
                            image.height,
                        )
                        .unwrap()
                    });
                    c.request["arguments"]["base_revision"] = json!(revision(&c.snapshot()));
                }
                let before = c.snapshot().version();
                assert_eq!(c.run(stop).err(), Some(Error::StorageUnavailable));
                if stop != Stop::Report {
                    if restart {
                        c.interrupt();
                    }
                    c.recover();
                    c.acknowledge();
                    assert!(
                        !c.local
                            .session
                            .lock()
                            .unwrap()
                            .notes()
                            .iter()
                            .any(|n| n["notice"] == "operation_no_page")
                    );
                } else {
                    if restart {
                        c.reopen();
                    }
                    let result = c.run(Stop::None).unwrap();
                    assert_eq!(result["disposition"]["changed"], false);
                    if tool == "replace_image" {
                        assert_eq!(result["already_so"], true)
                    } else {
                        assert_eq!(result["created"], false)
                    }
                    assert_eq!(c.run(Stop::None).unwrap(), result);
                    c.assert_no_change_note();
                }
                assert_eq!(before, c.snapshot().version());
                assert_eq!(c.count(), usize::from(tool == "ensure_file_note"));
                c.publish(0);
            }
        }
    }
}

#[test]
fn returning_an_older_note_never_grants_permission_to_edit_it_or_the_unused_candidate() {
    for restart in [false, true] {
        let mut c = Case::named("ensure_file_note");
        let old = c.old_note();
        c.local.session.lock().unwrap().restrict_page_edits();
        let answer = c.run(Stop::None).unwrap();
        let candidate = c.record().store.document;
        assert_ne!(candidate, old);
        assert_eq!(answer["note_id"], json!(old));
        assert_eq!(answer["created"], false);
        if restart {
            c.reopen();
        }
        assert_eq!(c.run(Stop::None).unwrap(), answer);
        for document in [old, candidate] {
            c.new_id();
            c.request = json!({"name":"edit_document","arguments":{"workspace_id":c.local.ws,"document_id":document,"operation_id":c.operation,"base_revision":revision(&c.snapshot()),"operations":[{"op":"insert","kind":"paragraph","parent_id":c.root.to_storage(),"text":"No"}]}});
            assert_eq!(c.run(Stop::None).err(), Some(Error::NotAllowed));
            assert!(
                c.local
                    .session
                    .lock()
                    .unwrap()
                    .operation(c.operation)
                    .is_none()
            );
        }
        c.publish(0);
    }
}

#[test]
fn a_file_in_trash_still_proves_its_own_note_and_a_mixed_reply_omits_an_old_one() {
    for restart in [false, true] {
        let mut c = Case::named("ensure_file_note");
        assert!(c.run(Stop::Write).is_err());
        c.memory
            .with_store(|s| {
                s.trash_document_entry(c.local.ws, c.file(), Timestamp::now(), None)
                    .unwrap()
            })
            .unwrap();
        if restart {
            c.interrupt();
        }
        c.recover();
        if restart {
            c.reopen();
        }
        let answer = c.run(Stop::None).unwrap();
        assert_eq!(answer["created"], true);
        assert_eq!(answer["present"], false);
        c.publish(1);

        let mut c = Case::named("ensure_file_note");
        let old = c.old_note();
        let answer = c.run(Stop::None).unwrap();
        if restart {
            c.reopen();
        }
        assert_eq!(answer["created"], false);
        assert_eq!(answer["note_id"], json!(old));
        assert_eq!(c.run(Stop::None).unwrap(), answer);
        c.new_id();
        c.request = json!({"name":"edit_document","arguments":{"workspace_id":c.local.ws,"document_id":c.local.page,
            "operation_id":c.operation,"base_revision":revision(&c.snapshot()),"operations":[
            {"op":"insert","kind":"paragraph","parent_id":c.root.to_storage(),"text":"Updated"}]}});
        assert_eq!(c.run(Stop::None).unwrap()["status"], "applied");
        c.assert_no_change_note();
        c.publish(1);
    }
}
