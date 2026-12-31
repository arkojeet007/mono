// SPDX-License-Identifier: MPL-2.0

//! **Web clips across saves** (PLAN Increment 5, S2), through `converse`
//! against a real Store served over its own routes
//! ([`crate::served_store`]): the generation search, *Web clips already
//! listed*, *Between the two pages* (D36), the Trash answer at the level of a
//! save (D46), a device that has not yet heard, and the divergence case (row
//! S7, D44). Each send is counted where the Store received it.

use std::time::Instant;

use clip::lookup::Lookup;
use clip::publish::{self, Generation, Outcome, STORE_CALL};
use koru_core::ids::{DocumentId, WorkspaceId, web_clips_document_id};
use koru_store_core::Timestamp;
use koru_store_core::manifest::Manifest;

use super::*;
use crate::facts::{Placed, StoreFacts};
use crate::served_store::{Served, store_document};

mod actions;
mod limits;

const HERE: &str = "store-here";
/// A peer id below any the Store draws, so the other device's entry wins
/// the tie, or above, so it loses (as `two_entries` in the Store's tests).
const WINS: u64 = 1;
const LOSES: u64 = u64::MAX - 1;

fn web_clips(workspace: WorkspaceId, generation: u64) -> DocumentId {
    web_clips_document_id(workspace, generation)
}

fn placed(served: &Served) -> Vec<Placed> {
    served
        .workspaces
        .iter()
        .map(|w| Placed {
            workspace: *w,
            profile: uuid::Uuid::nil(),
        })
        .collect()
}

fn contact(served: &Served) -> Contact {
    let refs: Vec<WorkspaceRef> = served
        .workspaces
        .iter()
        .enumerate()
        .map(|(n, w)| WorkspaceRef {
            id: w.as_uuid(),
            name: format!("W{n}"),
        })
        .collect();
    Contact {
        koru_store: HERE.into(),
        front: Some((refs[0].clone(), 60_000)),
        workspaces: refs,
    }
}

/// One helper run: `hello`, then `rest`, against the served Store.
fn talk(served: &Served, hello: serde_json::Value, rest: &[serde_json::Value]) -> Vec<FromHelper> {
    let facts = StoreFacts::new(&served.client, placed(served));
    let body = serde_json::to_vec(&hello).unwrap();
    let Ok(FromExtension::Hello(hello)) = contract::decode_from_extension(&body) else {
        panic!("not a hello");
    };
    let input = framed(rest);
    let mut written = Vec::new();
    converse(
        &contact(served),
        &served.store_port(),
        &served.store_port(),
        &facts,
        &hello,
        &mut input.as_slice(),
        &mut written,
    );
    answers(&written)
}

fn page(clip: uuid::Uuid, workspace: WorkspaceId) -> Vec<serde_json::Value> {
    vec![
        serde_json::json!({
            "type": "begin", "clip_id": clip, "workspace_id": workspace.as_uuid(),
            "clicked_at": 1, "kind": "article", "url": "https://example.org/",
            "title": "A page", "still_loading": false, "text_cut": false,
            "picture_count": 0
        }),
        serde_json::json!({
            "type": "chunk", "clip_id": clip, "part": "markdown", "seq": 0,
            "data": "U29tZSB3b3JkcyB3b3J0aCBrZWVwaW5nLg==", "last": true
        }),
        serde_json::json!({
            "type": "commit", "clip_id": clip, "sent": [], "left_out": [],
            "closed_early": false
        }),
    ]
}

/// A first try at saving a new clip into `workspace`: its id, and the
/// helper's answers.
fn save(served: &Served, workspace: WorkspaceId) -> (DocumentId, Vec<FromHelper>) {
    let clip = uuid::Uuid::new_v4();
    let hello = serde_json::json!({
        "type": "hello", "protocol": 1, "extension_version": "0.1.0",
        "browser": "chrome", "clip_id": clip, "recheck": []
    });
    (
        DocumentId::from_uuid(clip),
        talk(served, hello, &page(clip, workspace)),
    )
}

/// The browser's retry of `clip`, bound to `workspace` on this Store.
fn retry(served: &Served, clip: DocumentId, workspace: WorkspaceId) -> Vec<FromHelper> {
    let hello = serde_json::json!({
        "type": "hello", "protocol": 1, "extension_version": "0.1.0",
        "browser": "chrome", "clip_id": clip.as_uuid(),
        "workspace_id": workspace.as_uuid(), "koru_store": HERE, "recheck": []
    });
    talk(served, hello, &page(clip.as_uuid(), workspace))
}

fn saved_in(answers: &[FromHelper]) -> Option<(WorkspaceId, bool)> {
    match answers.last() {
        Some(FromHelper::Saved(saved)) => {
            Some((WorkspaceId::from_uuid(saved.workspace.id), saved.replayed))
        }
        _ => None,
    }
}

fn error_of(answers: &[FromHelper]) -> Option<Code> {
    match answers.last()? {
        FromHelper::Error(error) => Some(error.code),
        _ => None,
    }
}

fn is_trashed(list: &Manifest, id: DocumentId) -> bool {
    list.is_trashed(store_document(id))
}

fn holds(list: &Manifest, id: DocumentId) -> bool {
    list.contains(store_document(id))
}

/// **S2, through the route:** a first save makes Web clips; a second lands
/// first under the same Web clips; Web clips is put in Trash, and the third
/// makes a new one. One send each, received by the Store.
#[test]
fn s2_second_save_lands_first_and_a_third_after_trash_makes_a_new_web_clips() {
    let served = Served::in_memory(1);
    let d = served.workspaces[0];

    let (first, answered) = save(&served, d);
    assert_eq!(saved_in(&answered), Some((d, false)), "{answered:?}");
    assert_eq!(served.imports(), 1);
    assert_eq!(served.children(d, None), [web_clips(d, 0)]);
    assert_eq!(served.children(d, Some(web_clips(d, 0))), [first]);

    let (second, answered) = save(&served, d);
    assert_eq!(saved_in(&answered), Some((d, false)), "{answered:?}");
    assert_eq!(served.imports(), 2);
    assert_eq!(
        served.children(d, Some(web_clips(d, 0))),
        [second, first],
        "the newest first, under the same Web clips"
    );
    assert!(!holds(&served.list(d), web_clips(d, 1)));

    served.trash(d, web_clips(d, 0));
    let (third, answered) = save(&served, d);
    assert_eq!(saved_in(&answered), Some((d, false)), "{answered:?}");
    assert_eq!(served.imports(), 3);
    let list = served.list(d);
    assert!(holds(&list, web_clips(d, 1)) && !is_trashed(&list, web_clips(d, 1)));
    assert_eq!(served.children(d, Some(web_clips(d, 1))), [third]);
    // The old one is still in Trash, with its clips.
    for id in [web_clips(d, 0), first, second] {
        assert!(is_trashed(&list, id), "{id:?} left Trash");
    }
}

/// §20 *Generations*, in a real Store: a Web clips page whose parent is in
/// Trash is stepped past though its own stamp is clear.
#[test]
fn web_clips_under_a_page_in_trash_is_stepped_past() {
    let served = Served::in_memory(1);
    let d = served.workspaces[0];
    save(&served, d);
    let folder = DocumentId::new();
    served.edit_list(d, |list| {
        list.add_document(store_document(folder), "Folder", "page", None)
            .unwrap();
        list.move_document(
            store_document(web_clips(d, 0)),
            Some(store_document(folder)),
            0,
        )
        .unwrap();
    });
    served.trash(d, folder);
    let list = served.list(d);
    assert!(is_trashed(&list, web_clips(d, 0)));

    let (clip, answered) = save(&served, d);
    assert_eq!(saved_in(&answered), Some((d, false)), "{answered:?}");
    assert_eq!(served.children(d, Some(web_clips(d, 1))), [clip]);
}

/// §20 *Generations*, in a real Store: the 65th creation, after 64
/// generations each put in Trash or removed from the list. One list read
/// and one location asked for the search, however many are stepped past.
#[test]
fn the_sixty_fifth_web_clips_is_made_after_sixty_four_are_gone() {
    let served = Served::in_memory(1);
    let d = served.workspaces[0];
    served.edit_list(d, |list| {
        for generation in 0..64 {
            let id = store_document(web_clips(d, generation));
            list.add_document(id, "Web clips", "page", None).unwrap();
            if generation % 2 == 0 {
                list.trash_document(id, Timestamp::now(), None).unwrap();
            } else {
                list.remove_document(id).unwrap();
            }
        }
    });
    let facts = StoreFacts::new(&served.client, placed(&served));
    let lists = Lookup::new(&facts, Instant::now() + STORE_CALL);
    assert_eq!(publish::generation(&lists, d), Ok(Generation::New(64)));
    assert_eq!((lists.list_reads(), lists.locates()), (1, 1));

    let (clip, answered) = save(&served, d);
    assert_eq!(saved_in(&answered), Some((d, false)), "{answered:?}");
    assert_eq!(served.children(d, Some(web_clips(d, 64))), [clip]);
    assert_eq!(served.imports(), 1);
}

/// **Web clips already listed,** old, edited and twice checkpointed, with
/// an edited clip under it: a new save sends the clip alone, creates
/// nothing and leaves Web clips as it was; the retry of the edited clip is
/// replayed from the list and writes nothing.
#[test]
fn web_clips_already_listed_old_edited_and_twice_checkpointed() {
    use koru_store_core::lifecycle::LiveDocument;
    use koru_store_core::ports::{UpdateBatch, UpdateOrigin, WorkspaceRepo as _};
    use koru_store_core::service::Backend as _;

    let served = Served::on_disk(1);
    let d = served.workspaces[0];
    let (first, answered) = save(&served, d);
    assert_eq!(saved_in(&answered), Some((d, false)));

    // Each of Web clips and the clip: its bytes now, one edit after them.
    let edited = |served: &Served, id: DocumentId| -> (Vec<u8>, Vec<u8>, loro::LoroDoc) {
        let bytes = served.with_store(|store| {
            store
                .snapshot(crate::served_store::store_workspace(d), store_document(id))
                .unwrap()
        });
        let doc = loro::LoroDoc::from_snapshot(&bytes).unwrap();
        let before = doc.oplog_vv();
        doc.get_map("edited").insert("by", "a window").unwrap();
        doc.commit();
        let update = doc.export(loro::ExportMode::updates(&before)).unwrap();
        (bytes, update, doc)
    };
    let pages = [web_clips(d, 0), first];
    let mut docs = Vec::new();
    for id in pages {
        let (_, update, doc) = edited(&served, id);
        served.with_store(|store| {
            let w = crate::served_store::store_workspace(d);
            store
                .apply_update(
                    w,
                    store_document(id),
                    update,
                    Timestamp::now(),
                    UpdateOrigin::Store,
                )
                .unwrap();
            store
                .flush(w, store_document(id), Timestamp::now())
                .unwrap();
        });
        docs.push(doc);
    }
    // Closed, two checkpoints taken with a second edit between them, so the
    // first update is pruned; then opened and served again.
    let served = served.reopen(|dir| {
        let mut repo = koru_store_sqlite::SqliteBackend::new(dir)
            .open_workspace(crate::served_store::store_workspace(d))
            .unwrap();
        for (id, doc) in pages.iter().zip(&docs) {
            let id = store_document(*id);
            let checkpoint = |doc: &loro::LoroDoc, seq: u64| {
                LiveDocument::from_snapshot(id, &doc.export(loro::ExportMode::Snapshot).unwrap())
                    .unwrap()
                    .checkpoint(seq, Timestamp::now())
                    .unwrap()
            };
            let seq = repo.checkpoints(id).unwrap().len() as u64 + 1;
            repo.commit_checkpoint(id, &checkpoint(doc, seq)).unwrap();
            let before = doc.oplog_vv();
            doc.get_map("edited").insert("again", true).unwrap();
            doc.commit();
            repo.commit_updates(&UpdateBatch {
                document: id,
                updates: vec![doc.export(loro::ExportMode::updates(&before)).unwrap()],
                version_vector: Vec::new(),
                frontiers: Vec::new(),
                received_at: Timestamp::now(),
                origins: vec![UpdateOrigin::Store],
            })
            .unwrap();
            repo.commit_checkpoint(id, &checkpoint(doc, seq + 1))
                .unwrap();
            assert!(repo.checkpoints(id).unwrap().len() >= 2);
        }
    });
    let bytes_of = |id: DocumentId| {
        served.with_store(|store| {
            store
                .snapshot(crate::served_store::store_workspace(d), store_document(id))
                .unwrap()
        })
    };
    let edits_of = |id: DocumentId| {
        let doc = loro::LoroDoc::from_snapshot(&bytes_of(id)).unwrap();
        (doc.get_map("edited").get_deep_value(), doc.oplog_vv())
    };
    let web_clips_before = edits_of(web_clips(d, 0));
    let first_before = edits_of(first);
    assert!(
        format!("{:?}", web_clips_before.0).contains("again"),
        "the edits survived the checkpoints"
    );
    let sent_before = served.imports();

    let (second, answered) = save(&served, d);
    assert_eq!(saved_in(&answered), Some((d, false)), "{answered:?}");
    assert_eq!(served.imports(), sent_before + 1, "one send");
    assert_eq!(
        served.children(d, None),
        [web_clips(d, 0)],
        "nothing created"
    );
    assert_eq!(served.children(d, Some(web_clips(d, 0))), [second, first]);
    assert_eq!(
        edits_of(web_clips(d, 0)),
        web_clips_before,
        "Web clips untouched"
    );

    let answered = retry(&served, first, d);
    assert_eq!(saved_in(&answered), Some((d, true)), "{answered:?}");
    assert_eq!(served.imports(), sent_before + 1, "the replay sent nothing");
    assert_eq!(edits_of(first), first_before, "the edited clip untouched");
}

/// **Between the two pages** (D36): two saves into a workspace that never
/// had a clip both find no Web clips and both send the pair. The one that
/// lands first keeps its Web clips; the second's Web clips is satisfied and
/// its clip stored under it. Each is sent once.
#[test]
fn two_first_saves_racing_share_one_web_clips_each_sent_once() {
    let served = Served::in_memory(1);
    let d = served.workspaces[0];
    let facts = StoreFacts::new(&served.client, placed(&served));
    let store = served.store_port();
    let capture = |clip: uuid::Uuid| {
        let mut capture = clip_capture();
        capture.begin.clip_id = clip;
        capture.begin.workspace_id = d.as_uuid();
        capture.commit.clip_id = clip;
        capture.markdown = "Words.".into();
        capture
    };
    let (a, b) = (uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
    // Both look before either sends.
    let first = Lookup::new(&facts, Instant::now() + STORE_CALL);
    let second = Lookup::new(&facts, Instant::now() + STORE_CALL);
    assert_eq!(publish::generation(&first, d), Ok(Generation::New(0)));
    assert_eq!(publish::generation(&second, d), Ok(Generation::New(0)));

    let outcome = publish::publish(&store, &facts, &first, d, &capture(a), "Web clips");
    assert!(matches!(outcome, Outcome::Saved { .. }), "{outcome:?}");
    let outcome = publish::publish(&store, &facts, &second, d, &capture(b), "Web clips");
    assert!(matches!(outcome, Outcome::Saved { .. }), "{outcome:?}");

    assert_eq!(served.imports(), 2, "each sent once");
    assert_eq!(served.children(d, None), [web_clips(d, 0)], "one Web clips");
    let mut under = served.children(d, Some(web_clips(d, 0)));
    under.sort_by_key(|id| id.as_uuid());
    let mut both = vec![DocumentId::from_uuid(a), DocumentId::from_uuid(b)];
    both.sort_by_key(|id| id.as_uuid());
    assert_eq!(under, both, "both clips under it");
}

/// **Between the two pages**, a cancel: in a workspace that never had a
/// clip, a cancel at the last moment it is honoured (the whole page sent,
/// the commit not yet) sends nothing and leaves the list with no Web clips.
/// The refusal half is the divergence case below.
#[test]
fn a_cancel_at_the_last_moment_leaves_no_web_clips() {
    let served = Served::in_memory(1);
    let d = served.workspaces[0];
    let clip = uuid::Uuid::new_v4();
    let hello = serde_json::json!({
        "type": "hello", "protocol": 1, "extension_version": "0.1.0",
        "browser": "chrome", "clip_id": clip, "recheck": []
    });
    let mut rest = page(clip, d);
    rest[2] = serde_json::json!({ "type": "cancel", "clip_id": clip });
    let answered = talk(&served, hello, &rest);
    assert!(
        matches!(answered.last(), Some(FromHelper::Cancelled(_))),
        "{answered:?}"
    );
    assert_eq!(served.imports(), 0, "nothing sent");
    let list = served.list(d);
    assert!(!holds(&list, web_clips(d, 0)));
    assert!(!holds(&list, DocumentId::from_uuid(clip)));
}

/// A page stored here at the top level, as the other device's clip's body
/// arrives before its place in the list does.
fn a_body_arrives(served: &Served, workspace: WorkspaceId, id: DocumentId) {
    let doc = loro::LoroDoc::new();
    doc.get_text("body").insert(0, "there").unwrap();
    doc.commit();
    served
        .client
        .import_documents(
            crate::served_store::store_workspace(workspace),
            vec![koru_store_client::ImportingDocument {
                id: store_document(id),
                title: "Clip there".into(),
                kind: "page".into(),
                mime: None,
                parent: None,
                index: None,
                trashed_at: None,
                snapshot: doc.export(loro::ExportMode::Snapshot).unwrap(),
            }],
        )
        .unwrap();
}

/// **The Trash answer at the level of a save** (D46), with either entry
/// winning: this device's first save makes Web clips; the other device's own
/// Web clips, with its own clip, was put in Trash before the first sync. The
/// merged page is in Trash with both clips. The next save steps past it to a
/// new generation. Restored, it takes the clips again, and a second sync
/// from the other device leaves it restored, with both clips.
#[test]
fn web_clips_trashed_on_another_device_before_the_first_sync() {
    for peer in [WINS, LOSES] {
        let served = Served::in_memory(1);
        let d = served.workspaces[0];
        let there = DocumentId::new();
        a_body_arrives(&served, d, there);
        let base = served.list_bytes(d);

        let (here, answered) = save(&served, d);
        assert_eq!(saved_in(&answered), Some((d, false)), "peer {peer}");
        let mut other = served.arrives(d, &base, peer, |list| {
            let clips = store_document(web_clips(d, 0));
            list.add_document(clips, "Web clips", "page", None).unwrap();
            list.move_document(store_document(there), Some(clips), 0)
                .unwrap();
            list.trash_document(clips, Timestamp::now(), Some("other"))
                .unwrap();
        });

        let list = served.list(d);
        for id in [web_clips(d, 0), here, there] {
            assert!(is_trashed(&list, id), "peer {peer}: {id:?} is not in Trash");
        }
        let mut under = served.children(d, Some(web_clips(d, 0)));
        under.sort_by_key(|id| id.as_uuid());
        let mut both = vec![here, there];
        both.sort_by_key(|id| id.as_uuid());
        assert_eq!(under, both, "peer {peer}: both clips under the merged page");

        let sent = served.imports();
        let (next, answered) = save(&served, d);
        assert_eq!(saved_in(&answered), Some((d, false)), "peer {peer}");
        assert_eq!(served.imports(), sent + 1);
        assert_eq!(
            served.children(d, Some(web_clips(d, 1))),
            [next],
            "peer {peer}"
        );

        served.restore(d, web_clips(d, 0));
        // The other device's next change, made without hearing the restore.
        served.arrives_from(d, &mut other, |list| {
            list.add_document(store_document(DocumentId::new()), "Later", "page", None)
                .unwrap();
        });
        let list = served.list(d);
        for id in [web_clips(d, 0), here, there] {
            assert!(
                !is_trashed(&list, id),
                "peer {peer}: {id:?} is still in Trash"
            );
        }

        let (last, answered) = save(&served, d);
        assert_eq!(saved_in(&answered), Some((d, false)), "peer {peer}");
        let under = served.children(d, Some(web_clips(d, 0)));
        assert_eq!(
            under.first(),
            Some(&last),
            "peer {peer}: the lowest live one again"
        );
        assert_eq!(
            served.children(d, Some(web_clips(d, 1))),
            [next],
            "peer {peer}: the newer one keeps its clip"
        );
    }
}

/// **A device that has not yet heard** (TECHNICAL §7): Web clips is put in
/// Trash elsewhere; this device, not yet told, saves a clip into it. After
/// the merge the clip is in Trash with its parent, and restoring the parent
/// brings it back.
#[test]
fn a_clip_saved_into_web_clips_put_in_trash_elsewhere_is_in_trash_with_it() {
    let served = Served::in_memory(1);
    let d = served.workspaces[0];
    let (first, _) = save(&served, d);
    let base = served.list_bytes(d);

    let (late, answered) = save(&served, d);
    assert_eq!(saved_in(&answered), Some((d, false)), "{answered:?}");
    served.arrives(d, &base, WINS, |list| {
        list.trash_document(
            store_document(web_clips(d, 0)),
            Timestamp::now(),
            Some("other"),
        )
        .unwrap();
    });
    let list = served.list(d);
    assert!(
        is_trashed(&list, late),
        "the late clip is in Trash with its parent"
    );
    let own_stamp = served.with_store(|store| {
        store
            .documents(crate::served_store::store_workspace(d))
            .unwrap()
            .into_iter()
            .find(|entry| entry.id == store_document(late))
            .map(|entry| entry.trashed_at.is_some())
    });
    assert_eq!(
        own_stamp,
        Some(false),
        "in Trash by its parent's stamp, not its own"
    );
    assert_eq!(
        served.children(d, Some(web_clips(d, 0))),
        [late, first],
        "nothing moved"
    );
    served.restore(d, web_clips(d, 0));
    assert!(!is_trashed(&served.list(d), late));
}

/// **The divergence case** (row S7, D44), through the route: another
/// workspace's list holds this workspace's Web clips, and nothing a quick
/// lookup reads shows it. The helper sends the pair once; the Store refuses
/// it whole; the browser is told `unconfirmed`, never `write_failed`, and
/// neither page is listed here.
#[test]
fn web_clips_claimed_by_another_workspace_is_unconfirmed_after_one_send() {
    let served = Served::in_memory(2);
    let (d, w) = (served.workspaces[0], served.workspaces[1]);
    let base = served.list_bytes(w);
    served.arrives(w, &base, WINS, |list| {
        list.add_document(store_document(web_clips(d, 0)), "Web clips", "page", None)
            .unwrap();
    });
    assert!(holds(&served.list(w), web_clips(d, 0)));
    assert_eq!(
        crate::facts::Reader::locate(&served.client, web_clips(d, 0)),
        Ok(None),
        "the claim is in the other list only"
    );

    let (clip, answered) = save(&served, d);
    assert_eq!(error_of(&answered), Some(Code::Unconfirmed), "{answered:?}");
    assert_eq!(served.imports(), 1, "one send");
    let list = served.list(d);
    assert!(!holds(&list, web_clips(d, 0)) && !holds(&list, clip));
}

/// §20 *Generations*: the 1,000th creation after as many removals, against
/// real lists and real purge events (`crate::fake_koru`). A purged id is
/// never returned.
#[test]
fn the_thousandth_web_clips_against_real_lists() {
    use crate::fake_koru::FakeKoru;

    let d = WorkspaceId::new();
    let koru = FakeKoru::new(&[d]);
    for generation in 0..999 {
        let id = web_clips(d, generation);
        match generation % 3 {
            0 => {
                koru.publish(d, id, None);
                koru.remove(d, id);
            }
            1 => {
                koru.publish(d, id, None);
                koru.trash(d, id);
            }
            _ => koru.purge(d, id),
        }
    }
    let facts = StoreFacts::new(
        &koru,
        vec![Placed {
            workspace: d,
            profile: uuid::Uuid::nil(),
        }],
    );
    let lists = Lookup::new(&facts, Instant::now() + STORE_CALL);
    assert_eq!(publish::generation(&lists, d), Ok(Generation::New(999)));
    assert_eq!(lists.locates(), 1);
}
