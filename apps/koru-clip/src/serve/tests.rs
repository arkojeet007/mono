// SPDX-License-Identifier: MPL-2.0
use super::*;

mod port;
use port::Port;

/// The port for `rest`: kept open after the bytes, as the browser keeps it,
/// when the helper will read on after `commit`; otherwise it ends with them.
/// Drop the [`port::Browser`] end once the helper has answered.
fn port_for(rest: &[serde_json::Value]) -> (Port, Option<port::Browser>) {
    let bytes = framed(rest);
    if rest.iter().any(|message| message["type"] == "commit") {
        let (port, browser) = Port::open(bytes);
        (port, Some(browser))
    } else {
        (Port::closed(bytes), None)
    }
}

mod saves;

fn framed(messages: &[serde_json::Value]) -> Vec<u8> {
    messages
        .iter()
        .flat_map(|message| frame::encode(message).unwrap())
        .collect()
}

fn answers(mut written: &[u8]) -> Vec<FromHelper> {
    let mut out = Vec::new();
    while let Some(body) = frame::read(&mut written).unwrap() {
        out.push(contract::decode_from_helper(&body).unwrap());
    }
    out
}

const CLIP: &str = "0d0d0d0d-0d0d-4d0d-8d0d-0d0d0d0d0d0d";

fn hello(extra: serde_json::Value) -> serde_json::Value {
    let mut hello = serde_json::json!({
        "type": "hello", "protocol": 1, "extension_version": "0.1.0",
        "browser": "chrome", "clip_id": CLIP, "recheck": []
    });
    hello
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    hello
}

/// `serve`, with a start that fails as a build with no Agent beside it
/// would: no test ever starts a real Agent.
fn run(root: Option<&Root>, input: &[serde_json::Value]) -> (End, Vec<FromHelper>) {
    run_starting(root, input, || {
        Err(koru_store_core::errors::Error::new(
            koru_store_core::Code::StoreUnreachable,
            "no Agent in a test",
        ))
    })
}

fn run_starting(
    root: Option<&Root>,
    input: &[serde_json::Value],
    start: impl FnOnce() -> koru_store_core::errors::Result<()>,
) -> (End, Vec<FromHelper>) {
    let input = framed(input);
    let mut written = Vec::new();
    let end = serve_reaching(
        root,
        |root, deadline| {
            koru_api_client::Client::ensure_by_starting(
                koru_channel::segment(),
                root,
                deadline,
                start,
            )
        },
        Port::closed(input),
        &mut written,
    );
    (end, answers(&written))
}

mod cold;

#[test]
fn a_missing_root_is_koru_unavailable_and_nothing_else_is_tried() {
    let (end, out) = run(None, &[hello(serde_json::json!({}))]);
    assert_eq!(end, End::Answered(Code::KoruUnavailable));
    assert_eq!(out.len(), 1);
}

#[test]
fn anything_but_hello_first_is_protocol() {
    let (end, _) = run(
        None,
        &[serde_json::json!({"type": "cancel", "clip_id": CLIP})],
    );
    assert_eq!(end, End::Answered(Code::Protocol));
}

/// An action reaches for Koru like a save does: with no Agent on the root,
/// `koru_unavailable`, and nothing was done.
#[test]
fn an_action_with_no_koru_is_koru_unavailable() {
    let empty = tempfile::tempdir().unwrap();
    let root = Root {
        path: empty.path().to_path_buf(),
        explicit: true,
    };
    for purpose in ["open", "undo"] {
        let (end, out) = run(
            Some(&root),
            &[hello(serde_json::json!({"purpose": purpose}))],
        );
        assert_eq!(end, End::Answered(Code::KoruUnavailable));
        assert_eq!(
            out,
            vec![FromHelper::error(
                Some(CLIP.parse().unwrap()),
                Code::KoruUnavailable
            )]
        );
    }
}

/// No Agent on an unrelated root: answered within the bound, as
/// `koru_unavailable`, never `refused`.
#[test]
fn no_koru_on_the_root_is_koru_unavailable() {
    let empty = tempfile::tempdir().unwrap();
    let root = Root {
        path: empty.path().to_path_buf(),
        explicit: true,
    };
    let started = Instant::now();
    let (end, _) = run(Some(&root), &[hello(serde_json::json!({}))]);
    assert_eq!(end, End::Answered(Code::KoruUnavailable));
    assert!(started.elapsed() < REACH_KORU);
}

#[test]
fn a_closed_port_before_anything_is_not_answered() {
    let (end, out) = run(None, &[]);
    assert_eq!((end, out.len()), (End::Done, 0));
}

#[test]
fn saved_names_every_missing_reason() {
    let mut capture = clip_capture();
    capture.begin.text_cut = true;
    capture.begin.still_loading = true;
    capture.commit.closed_early = true;
    let workspace = WorkspaceRef {
        id: uuid::Uuid::nil(),
        name: "W".into(),
    };
    let saved = saved(&capture, workspace, 6, 2);
    assert_eq!(
        (saved.pictures_kept, saved.pictures_total),
        (Some(4), Some(6))
    );
    let reasons: Vec<_> = saved.missing.iter().map(|missing| missing.reason).collect();
    assert_eq!(
        reasons,
        vec![
            MissingReason::Pictures,
            MissingReason::Text,
            MissingReason::StillLoading,
            MissingReason::ClosedEarly
        ]
    );
    assert!(!saved.replayed);
}

fn clip_capture() -> Capture {
    let begin: contract::Begin = serde_json::from_value(serde_json::json!({
        "clip_id": CLIP, "workspace_id": CLIP, "clicked_at": 1, "kind": "article",
        "url": "https://example.org/", "title": "t", "still_loading": false,
        "text_cut": false, "picture_count": 0
    }))
    .unwrap();
    Capture {
        commit: contract::Commit {
            clip_id: begin.clip_id,
            sent: vec![],
            left_out: vec![],
            closed_early: false,
        },
        begin,
        markdown: String::new(),
        listed: Default::default(),
    }
}

// ---------------------------------------------------------------- the lookup
//
// TECHNICAL §20's scenarios for Increment 4, through `converse`, against a
// Koru fake holding real lists (`crate::fake_koru`).

mod conversations {
    use clip::publish::{Answer, Failure};
    use koru_core::ids::{DocumentId, WorkspaceId};

    use super::*;
    use crate::facts::{Placed, StoreFacts};
    use crate::fake_koru::FakeKoru;

    mod actions;

    const HERE: &str = "store-here";
    const OTHER: &str = "store-other";

    struct Koru {
        koru: FakeKoru,
        workspaces: Vec<WorkspaceId>,
    }

    fn koru(count: usize) -> Koru {
        let workspaces: Vec<WorkspaceId> = (0..count).map(|_| WorkspaceId::new()).collect();
        Koru {
            koru: FakeKoru::new(&workspaces),
            workspaces,
        }
    }

    impl Koru {
        fn d(&self) -> WorkspaceId {
            self.workspaces[0]
        }

        fn contact(&self) -> Contact {
            let refs: Vec<WorkspaceRef> = self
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

        fn talk(&self, hello: serde_json::Value, rest: &[serde_json::Value]) -> Vec<FromHelper> {
            let placed = self
                .workspaces
                .iter()
                .map(|w| Placed {
                    workspace: *w,
                    profile: uuid::Uuid::nil(),
                })
                .collect();
            let facts = StoreFacts::new(&self.koru, placed);
            let body = serde_json::to_vec(&hello).unwrap();
            let Ok(FromExtension::Hello(hello)) = contract::decode_from_extension(&body) else {
                panic!("not a hello");
            };
            let (port, browser) = port_for(rest);
            let mut written = Vec::new();
            converse(
                &self.contact(),
                &self.koru,
                &self.koru,
                &facts,
                &hello,
                port,
                &mut written,
            );
            drop(browser);
            answers(&written)
        }

        /// The whole save of `clip` into `D`.
        fn save(&self, clip: uuid::Uuid, retry: bool) -> Vec<FromHelper> {
            let mut hello = serde_json::json!({
                "type": "hello", "protocol": 1, "extension_version": "0.1.0",
                "browser": "chrome", "clip_id": clip, "recheck": []
            });
            if retry {
                hello["workspace_id"] = serde_json::json!(self.d().as_uuid());
                hello["koru_store"] = serde_json::json!(HERE);
            }
            self.talk(hello, &page(clip, self.d()))
        }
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

    fn retry_hello(clip: uuid::Uuid, workspace: WorkspaceId, store: &str) -> serde_json::Value {
        serde_json::json!({
            "type": "hello", "protocol": 1, "extension_version": "0.1.0",
            "browser": "chrome", "clip_id": clip, "workspace_id": workspace.as_uuid(),
            "koru_store": store, "recheck": []
        })
    }

    fn doc(clip: uuid::Uuid) -> DocumentId {
        DocumentId::from_uuid(clip)
    }

    fn replayed_in(answers: &[FromHelper]) -> Option<WorkspaceId> {
        match answers.last() {
            Some(FromHelper::Saved(saved)) if saved.replayed => {
                assert_eq!((saved.pictures_kept, saved.pictures_total), (None, None));
                Some(WorkspaceId::from_uuid(saved.workspace.id))
            }
            _ => None,
        }
    }

    fn code_of(answers: &[FromHelper]) -> Option<(Code, Option<Cause>)> {
        match answers.last()? {
            FromHelper::Error(error) => Some((error.code, error.cause)),
            _ => None,
        }
    }

    /// TECHNICAL §20, *Lost answer*: the retry answers `replayed` and writes
    /// nothing; the same after the clip is put in Trash, and after it is
    /// removed for good, each answers `clip_gone`, with an id that was valid
    /// a moment before.
    #[test]
    fn lost_answer_then_trash_then_removed_for_good() {
        let k = koru(1);
        let clip = uuid::Uuid::new_v4();
        let first = k.save(clip, false);
        assert!(matches!(first.last(), Some(FromHelper::Saved(s)) if !s.replayed));
        assert_eq!(k.koru.sends.get(), 1);

        assert_eq!(replayed_in(&k.save(clip, true)), Some(k.d()));
        assert_eq!(k.koru.sends.get(), 1, "the retry wrote something");

        k.koru.trash(k.d(), doc(clip));
        assert_eq!(
            code_of(&k.save(clip, true)),
            Some((Code::ClipGone, Some(Cause::Trash)))
        );
        k.koru.remove(k.d(), doc(clip));
        k.koru.purge(k.d(), doc(clip));
        assert_eq!(
            code_of(&k.save(clip, true)),
            Some((Code::ClipGone, Some(Cause::Removed)))
        );
        assert_eq!(k.koru.sends.get(), 1);
    }

    /// TECHNICAL §20, *A moved clip*: a lost answer, then the clip moved from
    /// A to B. The retry answers `replayed` naming B and writes nothing;
    /// exactly one page exists, in B.
    #[test]
    fn a_moved_clip_is_replayed_where_it_is_now() {
        let k = koru(2);
        let (a, b) = (k.workspaces[0], k.workspaces[1]);
        let clip = uuid::Uuid::new_v4();
        k.save(clip, false);
        k.koru.remove(a, doc(clip));
        k.koru.publish(b, doc(clip), None);
        assert_eq!(replayed_in(&k.save(clip, true)), Some(b));
        assert_eq!(k.koru.sends.get(), 1);
        assert_eq!(
            (k.koru.holds(a, doc(clip)), k.koru.holds(b, doc(clip))),
            (false, true)
        );
    }

    /// TECHNICAL §20, *Listed, restarted, no location*: the list holds the
    /// clip and the catalog never recorded where. The lookup finds it through
    /// the destination's list.
    #[test]
    fn listed_with_no_location_is_found_through_the_list() {
        let k = koru(1);
        let clip = uuid::Uuid::new_v4();
        k.koru.publish(k.d(), doc(clip), None);
        k.koru.locations.borrow_mut().clear();
        assert_eq!(replayed_in(&k.save(clip, true)), Some(k.d()));
        assert_eq!(k.koru.sends.get(), 0);
    }

    /// TECHNICAL §20, *Another Store answers*: a record bound to Store A,
    /// absent here, is `elsewhere` and nothing is sent to this Store. Q10
    /// (§19 item 25): a save that reached this Store before its identity was
    /// reset is found where a list holds it and becomes **Saved**.
    #[test]
    fn another_store_answers_elsewhere_and_a_reset_identity_still_finds_its_clip() {
        let k = koru(1);
        let absent = uuid::Uuid::new_v4();
        let out = k.talk(retry_hello(absent, k.d(), OTHER), &page(absent, k.d()));
        assert_eq!(code_of(&out), Some((Code::OtherStore, None)));
        assert_eq!(k.koru.sends.get(), 0);

        let listed = uuid::Uuid::new_v4();
        k.koru.publish(k.d(), doc(listed), None);
        let out = k.talk(retry_hello(listed, k.d(), OTHER), &[]);
        assert_eq!(replayed_in(&out), Some(k.d()));
    }

    /// TECHNICAL §20, *One send*: the Store holds the publication; the helper
    /// answers `unconfirmed` having sent exactly once.
    #[test]
    fn no_answer_is_unconfirmed_after_exactly_one_send() {
        let k = koru(1);
        *k.koru.importer.borrow_mut() = Some(Box::new(|_, _, _| Err(Failure::MayHaveBeenSent)));
        let out = k.save(uuid::Uuid::new_v4(), false);
        assert_eq!(code_of(&out), Some((Code::Unconfirmed, None)));
        assert_eq!(k.koru.sends.get(), 1);
    }

    /// TECHNICAL §20, *The endpoint moved*: the pinned send sent nothing
    /// (`crates/koru-store-client/src/http/once/tests.rs` counts the bodies),
    /// and the helper answers `koru_unavailable`.
    #[test]
    fn a_publication_that_could_not_be_sent_is_koru_unavailable() {
        let k = koru(1);
        *k.koru.importer.borrow_mut() = Some(Box::new(|_, _, _| Err(Failure::NotSent)));
        let out = k.save(uuid::Uuid::new_v4(), false);
        assert_eq!(code_of(&out), Some((Code::KoruUnavailable, None)));
    }

    /// The read-back after `document_exists`: listed is `replayed`; a body
    /// with no list entry is `unconfirmed`, never **Saved**.
    #[test]
    fn the_read_back_saves_only_from_a_list() {
        let k = koru(1);
        let listed = uuid::Uuid::new_v4();
        *k.koru.importer.borrow_mut() = Some(Box::new(move |koru, workspace, entries| {
            koru.publish(workspace, doc(listed), None);
            Ok(vec![
                Answer::Refused("document_exists".into());
                entries.len()
            ])
        }));
        assert_eq!(replayed_in(&k.save(listed, false)), Some(k.d()));

        let provisioned = uuid::Uuid::new_v4();
        *k.koru.importer.borrow_mut() = Some(Box::new(move |koru, workspace, entries| {
            koru.locations
                .borrow_mut()
                .insert(doc(provisioned), workspace);
            Ok(vec![
                Answer::Refused("document_exists".into());
                entries.len()
            ])
        }));
        assert_eq!(
            code_of(&k.save(provisioned, false)),
            Some((Code::Unconfirmed, None))
        );
    }

    /// Rows 6 to 8 at `hello` are `unconfirmed`, nothing sent (D35, D43); row
    /// 9 is `koru_unavailable`, nothing sent.
    #[test]
    fn unclear_ownership_and_failed_reads_send_nothing() {
        let k = koru(2);
        let located = uuid::Uuid::new_v4();
        k.koru
            .locations
            .borrow_mut()
            .insert(doc(located), k.workspaces[1]);
        let once = uuid::Uuid::new_v4();
        k.koru.publish(k.d(), doc(once), None);
        k.koru.remove(k.d(), doc(once));
        for clip in [located, once] {
            assert_eq!(
                code_of(&k.save(clip, true)),
                Some((Code::Unconfirmed, None))
            );
        }
        k.koru.queued.borrow_mut().insert(k.d());
        assert_eq!(
            code_of(&k.save(uuid::Uuid::new_v4(), true)),
            Some((Code::KoruUnavailable, None))
        );
        assert_eq!(k.koru.sends.get(), 0);
    }

    /// A retry whose destination this Store no longer has, and no list
    /// holds the clip: `workspace_gone`, naming the front workspace.
    #[test]
    fn a_destination_this_store_lacks_is_workspace_gone() {
        let k = koru(1);
        let gone = WorkspaceId::new();
        let clip = uuid::Uuid::new_v4();
        let out = k.talk(retry_hello(clip, gone, HERE), &[]);
        match out.as_slice() {
            [FromHelper::Error(error)] => {
                assert_eq!(error.code, Code::WorkspaceGone);
                assert_eq!(error.front.as_ref().map(|w| w.id), Some(k.d().as_uuid()));
            }
            other => panic!("{other:?}"),
        }
    }

    /// Each recheck by the rule, in its own workspace (the `recheck` column).
    #[test]
    fn rechecks_answer_saved_gone_absent_and_elsewhere() {
        let k = koru(2);
        let (saved, trashed, absent, elsewhere) = (
            uuid::Uuid::new_v4(),
            uuid::Uuid::new_v4(),
            uuid::Uuid::new_v4(),
            uuid::Uuid::new_v4(),
        );
        k.koru.publish(k.workspaces[1], doc(saved), None);
        k.koru.publish(k.d(), doc(trashed), None);
        k.koru.trash(k.d(), doc(trashed));
        let entry = |clip: uuid::Uuid, workspace: WorkspaceId, store: &str| serde_json::json!({"clip_id": clip, "workspace_id": workspace.as_uuid(), "koru_store": store});
        let hello = serde_json::json!({
            "type": "hello", "protocol": 1, "extension_version": "0.1.0",
            "browser": "chrome", "clip_id": uuid::Uuid::new_v4(), "recheck": [
                entry(saved, k.d(), HERE),
                entry(trashed, k.d(), HERE),
                entry(absent, k.d(), HERE),
                entry(elsewhere, k.d(), OTHER),
            ]
        });
        let out = k.talk(hello, &[]);
        let Some(FromHelper::Ready(ready)) = out.first() else {
            panic!("{out:?}");
        };
        let answers: Vec<_> = ready
            .rechecked
            .iter()
            .map(|r| (r.clip_id, r.answer, r.workspace.as_ref().map(|w| w.id)))
            .collect();
        assert_eq!(
            answers,
            vec![
                (saved, RecheckAnswer::Saved, Some(k.workspaces[1].as_uuid())),
                (trashed, RecheckAnswer::Gone, None),
                (absent, RecheckAnswer::Absent, None),
                (elsewhere, RecheckAnswer::Elsewhere, None),
            ]
        );
    }

    /// TECHNICAL §20, third round, *An old request arriving late*, at the
    /// helper (PLAN Increment 10): a new helper's lookup finds nothing, and a
    /// `cancel` is answered `cancelled` without `final`, so the browser keeps
    /// the record withdrawn. The old request is then let through; the next
    /// `hello`, opened for an unrelated save, reports the clip found.
    #[test]
    fn an_old_request_arriving_late_is_cancelled_without_final_and_then_found() {
        let k = koru(1);
        let clip = uuid::Uuid::new_v4();
        let out = k.talk(
            retry_hello(clip, k.d(), HERE),
            &[serde_json::json!({"type": "cancel", "clip_id": clip})],
        );
        match out.as_slice() {
            [FromHelper::Ready(_), FromHelper::Cancelled(cancelled)] => {
                assert_eq!(cancelled.clip_id, clip);
                assert_eq!(cancelled.is_final, None, "no authority to say never (D22)");
            }
            other => panic!("{other:?}"),
        }
        assert!(!k.koru.holds(k.d(), doc(clip)));
        // The request held from before arrives.
        k.koru.publish(k.d(), doc(clip), None);
        let hello = serde_json::json!({
            "type": "hello", "protocol": 1, "extension_version": "0.1.0",
            "browser": "chrome", "clip_id": uuid::Uuid::new_v4(), "recheck": [
                {"clip_id": clip, "workspace_id": k.d().as_uuid(), "koru_store": HERE},
            ]
        });
        let out = k.talk(hello, &[]);
        let Some(FromHelper::Ready(ready)) = out.first() else {
            panic!("{out:?}");
        };
        assert_eq!(ready.rechecked.len(), 1);
        assert_eq!(ready.rechecked[0].answer, RecheckAnswer::Saved);
        assert_eq!(
            ready.rechecked[0].workspace.as_ref().map(|w| w.id),
            Some(k.d().as_uuid())
        );
    }

    /// TECHNICAL §20, fourth round, *No negative without authority*: from the
    /// right Store, a clip that is not there is `absent` on every contact,
    /// never `never` (P6 is not in slice 1, D22), so the browser never lets
    /// the record go on it.
    #[test]
    fn a_clip_not_there_is_absent_on_every_contact_and_never_never() {
        let k = koru(1);
        let clip = uuid::Uuid::new_v4();
        for _ in 0..5 {
            let hello = serde_json::json!({
                "type": "hello", "protocol": 1, "extension_version": "0.1.0",
                "browser": "chrome", "clip_id": uuid::Uuid::new_v4(), "recheck": [
                    {"clip_id": clip, "workspace_id": k.d().as_uuid(), "koru_store": HERE},
                ]
            });
            let out = k.talk(hello, &[]);
            let Some(FromHelper::Ready(ready)) = out.first() else {
                panic!("{out:?}");
            };
            assert_eq!(ready.rechecked[0].answer, RecheckAnswer::Absent);
        }
    }
}

// ---------------------------------------------------------------- the cost
//
// PLAN, Increment 4, *Cost*, each measured separately. Ignored in the
// ordinary run for their time; run with
// `cargo test -p koru-clip cost -- --ignored --nocapture`, and the numbers go
// to EXECUTION.md.

mod cost {
    use std::time::Instant;

    use koru_core::ids::{DocumentId, WorkspaceId};

    use super::*;
    use crate::facts::{Placed, Reader as _, StoreFacts};
    use crate::fake_koru::{FakeKoru, store_document};
    use clip::lookup::{Destination, Lookup, Row};

    fn fill(koru: &FakeKoru, workspace: WorkspaceId, entries: usize) {
        koru.edit(workspace, |list| {
            for n in 0..entries {
                list.add_document(
                    store_document(DocumentId::new()),
                    &format!("Page {n}"),
                    "page",
                    None,
                )
                .unwrap();
            }
        });
    }

    fn placed(workspaces: &[WorkspaceId]) -> Vec<Placed> {
        workspaces
            .iter()
            .map(|w| Placed {
                workspace: *w,
                profile: uuid::Uuid::nil(),
            })
            .collect()
    }

    /// Two lists a lookup at most, on workspaces of 10,000 entries: the clip
    /// moved from `D` to `W` (row 2), the costliest row that matches early.
    #[test]
    #[ignore = "a measurement; run on purpose"]
    fn a_lookup_on_a_workspace_of_ten_thousand_entries() {
        let (d, w) = (WorkspaceId::new(), WorkspaceId::new());
        let koru = FakeKoru::new(&[d, w]);
        let started = Instant::now();
        fill(&koru, d, 10_000);
        fill(&koru, w, 10_000);
        let built = started.elapsed();
        let clip = DocumentId::new();
        koru.publish(d, clip, None);
        koru.remove(d, clip);
        koru.publish(w, clip, None);
        let bytes = koru
            .verified(d, koru.manifest_id(d).unwrap())
            .unwrap()
            .unwrap()
            .len();
        koru.list_reads.set(0);
        let facts = StoreFacts::new(&koru, placed(&[d, w]));
        let mut timings = Vec::new();
        for _ in 0..5 {
            let lookup = Lookup::new(&facts, Instant::now() + STORE_CALL);
            let started = Instant::now();
            let row = lookup.row(clip, Destination::Known(d), true);
            timings.push(started.elapsed());
            assert_eq!(row, Row::Held { workspace: w });
            assert_eq!(lookup.list_reads(), 2, "more than two lists for one lookup");
        }
        println!(
            "COST lookup: 10,000 entries a list, list snapshot {bytes} bytes; built in {built:?}; \
             lists read a lookup = 2; per lookup {timings:?}"
        );
    }

    /// A `hello` carrying 20 rechecks, each in a different workspace of
    /// 1,000 entries.
    #[test]
    #[ignore = "a measurement; run on purpose"]
    fn a_hello_with_twenty_rechecks_across_workspaces() {
        let workspaces: Vec<WorkspaceId> = (0..21).map(|_| WorkspaceId::new()).collect();
        let koru = FakeKoru::new(&workspaces);
        for w in &workspaces {
            fill(&koru, *w, 1_000);
        }
        let mut recheck = Vec::new();
        for w in &workspaces[1..] {
            let clip = DocumentId::new();
            koru.publish(*w, clip, None);
            recheck.push(serde_json::json!({
                "clip_id": clip.as_uuid(), "workspace_id": w.as_uuid(), "koru_store": "store-here"
            }));
        }
        let refs: Vec<WorkspaceRef> = workspaces
            .iter()
            .map(|w| WorkspaceRef {
                id: w.as_uuid(),
                name: "W".into(),
            })
            .collect();
        let contact = Contact {
            koru_store: "store-here".into(),
            front: Some((refs[0].clone(), 60_000)),
            workspaces: refs,
        };
        let body = serde_json::to_vec(&serde_json::json!({
            "type": "hello", "protocol": 1, "extension_version": "0.1.0",
            "browser": "chrome", "clip_id": uuid::Uuid::new_v4(), "recheck": recheck
        }))
        .unwrap();
        let Ok(FromExtension::Hello(hello)) = contract::decode_from_extension(&body) else {
            panic!("not a hello");
        };
        koru.list_reads.set(0);
        let facts = StoreFacts::new(&koru, placed(&workspaces));
        let mut written = Vec::new();
        let started = Instant::now();
        converse(
            &contact,
            &koru,
            &koru,
            &facts,
            &hello,
            Port::closed(Vec::new()),
            &mut written,
        );
        let took = started.elapsed();
        let out = answers(&written);
        let Some(FromHelper::Ready(ready)) = out.first() else {
            panic!("{out:?}");
        };
        assert_eq!(ready.rechecked.len(), 20);
        assert!(
            ready
                .rechecked
                .iter()
                .all(|r| r.answer == RecheckAnswer::Saved)
        );
        println!(
            "COST hello: 20 rechecks in 20 workspaces of 1,000 entries; lists read = {}; \
             system documents read = {}; hello answered in {took:?}",
            koru.list_reads.get(),
            facts.system_reads()
        );
    }
}
