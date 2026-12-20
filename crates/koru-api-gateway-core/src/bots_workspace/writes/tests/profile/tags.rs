// SPDX-License-Identifier: MPL-2.0
use super::*;
use koru_bots_engine::reach::Reach;
use koru_core::{SystemDoc, TagId};

struct Table {
    id: DocumentId,
    ws: WorkspaceId,
    doc: SystemDoc,
}
impl Table {
    fn new(c: &Case, ws: WorkspaceId) -> Self {
        let id = c
            .memory
            .with_store(|s| {
                s.create_document(ws, "", "koru-system", None, None, Timestamp::now())
                    .unwrap()
                    .0
            })
            .unwrap();
        let mut doc = SystemDoc::create().unwrap();
        doc.create_tag("One", None, 1).unwrap();
        doc.create_tag("Two", None, 2).unwrap();
        let table = Self { id, ws, doc };
        table.save(c);
        table
    }
    fn save(&self, c: &Case) {
        c.memory
            .client()
            .apply_document_update(
                self.ws,
                self.id,
                self.doc.export_snapshot().unwrap(),
                Timestamp::now(),
            )
            .unwrap()
            .unwrap();
    }
    fn unchanged(&self, c: &Case) {
        let actual = c
            .memory
            .with_store(|s| s.version(self.ws, self.id).unwrap())
            .unwrap();
        assert_eq!(actual, self.doc.version());
    }
    fn remove(&mut self, c: &Case, id: TagId) {
        let into = self.doc.create_tag("Kept", None, 4).unwrap();
        assert!(self.doc.merge_tags(id, into).unwrap());
        self.save(c);
        assert!(self.doc.tags().iter().all(|entry| entry.id != id));
    }
}

fn tagged(c: &Case, ws: WorkspaceId, create: bool, names: &[&str]) -> Value {
    let mut ops = vec![
        json!({"op":"insert","node_id":"target","parent_id":if create{"root".to_owned()}else{c.root.to_storage()},"kind":"paragraph","text":"New"}),
    ];
    for name in names {
        ops.push(json!({"op":"add_tag","node_id":"target","expected":"New","tag":name}));
    }
    if create {
        json!({"name":"create_document","arguments":{"workspace_id":ws,"operation_id":c.operation,"title":"Tagged","initial_operations":ops}})
    } else {
        json!({"name":"edit_document","arguments":{"workspace_id":ws,"document_id":c.local.page,"operation_id":c.operation,"base_revision":revision(&c.snapshot()),"operations":ops}})
    }
}

#[test]
fn full_edit_resolves_ids_on_both_forms_and_refuses_raw_unknown_tag_attributes() {
    for at_home in [true, false] {
        for create in [true, false] {
            for use_attribute in [true, false] {
                if use_attribute && create {
                    continue;
                }
                let mut c = Case::target(true, at_home);
                let ws = c.local.ws;
                let table = Table::new(&c, ws);
                let missing = Uuid::new_v4().to_string();
                let body = if create {
                    "initial_operations"
                } else {
                    "operations"
                };
                for name in [missing.clone(), table.doc.tags()[0].id.to_storage()] {
                    c.request = tagged(&c, ws, create, &[]);
                    let op = if use_attribute {
                        json!({"op":"set_attribute","node_id":"target","expected":"New","key":"koru.tag","value":{"type":"text","value":name}})
                    } else {
                        json!({"op":"add_tag","node_id":"target","expected":"New","tag_id":name})
                    };
                    c.request["arguments"][body]
                        .as_array_mut()
                        .unwrap()
                        .push(op);
                    let version = c.snapshot().version();
                    let answer = c.run(Stop::None).unwrap();
                    if name == missing {
                        assert_eq!(answer["code"], "tag_not_found", "{answer}");
                        assert_eq!(answer["details"]["tag"], missing);
                        assert!(
                            c.local
                                .session
                                .lock()
                                .unwrap()
                                .operation(c.operation)
                                .is_none()
                        );
                        assert_eq!(c.snapshot().version(), version);
                    } else {
                        assert_eq!(answer["status"], "applied", "{answer}");
                        assert_eq!(c.run(Stop::None).unwrap(), answer);
                    }
                    table.unchanged(&c);
                }
            }
            let mut c = Case::target(true, at_home);
            let table = Table::new(&c, c.local.ws);
            c.request = tagged(&c, c.local.ws, create, &[]);
            let body = if create {
                "initial_operations"
            } else {
                "operations"
            };
            c.request["arguments"][body][0]["kind"] = json!("task");
            let answer = c.run(Stop::None).unwrap();
            assert_eq!(answer["status"], "applied", "{answer}");
            assert!(c.record().prepared.tags.is_empty());
            table.unchanged(&c);
        }
    }
}

#[test]
fn a_missing_tag_refuses_the_whole_request_without_consuming_its_id() {
    for create in [true, false] {
        for names in [&["Missing"][..], &["One", "Two", "Missing"][..]] {
            for restart in [false, true] {
                let mut c = Case::new(true);
                let ws = c.local.ws;
                let mut table = Table::new(&c, ws);
                c.request = tagged(&c, ws, create, names);
                let version = c.snapshot().version();
                let entries = || {
                    c.memory
                        .with_store(|s| s.documents(ws).unwrap().len())
                        .unwrap()
                };
                let count = entries();
                let no = c.run(Stop::None).unwrap();
                assert_eq!(no["code"], "tag_not_found", "{no}");
                assert_eq!(no["details"]["tag"], "Missing");
                assert!(
                    c.local
                        .session
                        .lock()
                        .unwrap()
                        .operation(c.operation)
                        .is_none()
                );
                assert_eq!(entries(), count);
                assert_eq!(version, c.snapshot().version());
                table.unchanged(&c);
                let added = table.doc.create_tag("Missing", None, 3).unwrap();
                table.save(&c);
                if restart {
                    c.reopen();
                }
                let answer = c.run(Stop::None).unwrap();
                assert_eq!(answer["status"], "applied", "{answer}");
                assert_eq!(c.record().prepared.tags.last(), Some(&added.as_uuid()));
                assert_eq!(c.run(Stop::None).unwrap(), answer);
                table.unchanged(&c);
                let document = c.record().store.document;
                let page = WorkspaceDoc::from_snapshot(
                    &c.memory
                        .with_store(|s| s.snapshot(ws, document).unwrap())
                        .unwrap(),
                )
                .unwrap();
                let root = page.children(Parent::Root).unwrap()[0];
                let tagged = page
                    .children(Parent::Node(root))
                    .unwrap()
                    .into_iter()
                    .map(|n| page.read(n).unwrap())
                    .find(|n| n.attr(koru_core::attributes::KEY_TAG).is_some())
                    .unwrap();
                assert_eq!(
                    tagged
                        .content
                        .attrs()
                        .iter()
                        .filter(|a| a.role == koru_core::attributes::KEY_TAG)
                        .count(),
                    names.len()
                );
                c.publish(1);
            }
        }
    }
}

#[test]
fn replay_uses_the_first_tag_identity_even_after_rename_or_removal() {
    for create in [true, false] {
        for remove in [true, false] {
            for restart in [true, false] {
                let mut c = Case::new(true);
                let ws = c.local.ws;
                let mut table = Table::new(&c, ws);
                let one = table.doc.tags()[0].id;
                c.request = tagged(&c, ws, create, &["ONE", "Two"]);
                if create {
                    c.request["arguments"]["parent_document_id"] = json!(c.local.page);
                }
                let answer = c.run(Stop::None).unwrap();
                assert_eq!(answer["status"], "applied", "{answer}");
                let saved = c.record().store.document;
                if create {
                    assert_eq!(
                        c.memory
                            .with_store(|s| s.document_entry(ws, saved).unwrap().unwrap().parent)
                            .unwrap(),
                        Some(c.local.page)
                    );
                }
                table.unchanged(&c);
                let version = c
                    .memory
                    .with_store(|s| s.version(ws, saved).unwrap())
                    .unwrap();
                if remove {
                    table.remove(&c, one);
                } else {
                    assert!(table.doc.rename_tag(one, "Renamed").unwrap());
                    table.save(&c);
                }
                if restart {
                    c.reopen();
                }
                assert_eq!(answer, c.run(Stop::None).unwrap());
                c.request = tagged(&c, ws, create, &["Missing"]);
                assert_eq!(c.run(Stop::None).err(), Some(Error::OperationConflict));
                assert_eq!(
                    c.memory
                        .with_store(|s| s.version(ws, saved).unwrap())
                        .unwrap(),
                    version
                );
                table.unchanged(&c);
                c.publish(1);
            }
        }
    }
}

#[test]
fn removal_before_the_effect_refuses_and_narrow_forms_never_offer_tags() {
    for create in [true, false] {
        let mut c = Case::new(true);
        let ws = c.local.ws;
        let mut table = Table::new(&c, ws);
        let one = table.doc.tags()[0].id;
        c.request = tagged(&c, ws, create, &["One"]);
        let version = c.snapshot().version();
        assert_eq!(c.run(Stop::Record).err(), Some(Error::StorageUnavailable));
        table.remove(&c, one);
        let result = c.run(Stop::None).unwrap();
        assert_eq!(result["status"], "refused");
        assert_eq!(result["code"], "tag_not_found");
        assert_eq!(result, c.run(Stop::None).unwrap());
        table.unchanged(&c);
        assert_eq!(version, c.snapshot().version());
        for reach in [None, Some(Reach::Workspace)] {
            let mut c = Case::new(true);
            c.local.session.lock().unwrap().set_test_reach(reach);
            c.request = tagged(&c, c.local.home, create, &["Missing"]);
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
    }
}
