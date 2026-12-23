// SPDX-License-Identifier: MPL-2.0

//! Where the crumb lands, and what it is when it gets there.

use koru_core::node::{AttrValue, BlobHash, Node};
use koru_core::schema::{Parent, WorkspaceDoc};
use koru_core::{DocumentId, DocumentReference, NodeId, WorkspaceId};

use super::*;

#[test]
fn assignment_checks_trash_and_missing_catalog_entries_before_publishing() {
    use koru_store_core::{ids, manifest::Manifest, model::Timestamp};
    let at = Timestamp::from_millis(123);
    let mut catalog = Manifest::create(ids::WorkspaceId::new(), "Workspace", at).unwrap();
    let parent = ids::DocumentId::new();
    let page = ids::DocumentId::new();
    catalog
        .add_document(parent, "Folder", "page", None)
        .unwrap();
    assert_eq!(
        assignment_live(&catalog.entries(), page).unwrap_err().code,
        koru_store_core::Code::DocumentNotFound
    );
    catalog
        .add_document(page, "Page", "page", Some(parent))
        .unwrap();
    assert!(assignment_live(&catalog.entries(), page).unwrap());
    catalog.trash_document(parent, at, None).unwrap();
    assert!(!assignment_live(&catalog.entries(), page).unwrap());
}

#[test]
fn assignment_never_resurrects_an_origin_deleted_in_flight_and_repair_preserves_edits() {
    let (mut workspace, document, root) = holding();
    let node = row(&mut workspace, root, "Draft");
    let pill = AssignmentPill {
        remove: None,
        workspace: WorkspaceId::new(),
        document,
        node,
        thread: uuid::Uuid::new_v4(),
        label: "@CFO".into(),
    };
    workspace.ws.insert_text(node, 5, " after edit").unwrap();
    workspace.ws.enable_undo();
    workspace.ws.trash(node, 1, None).unwrap();
    let version = workspace.ws.version();
    assert!(pill.insert(&mut workspace.ws).is_err());
    assert_eq!(workspace.ws.version(), version);
    assert!(workspace.ws.undo().unwrap());
    pill.insert(&mut workspace.ws).unwrap();
    let repaired = workspace.ws.version();
    pill.insert(&mut workspace.ws).unwrap();
    assert_eq!(workspace.ws.version(), repaired);
    assert_eq!(
        workspace.ws.read(node).unwrap().content.as_text().unwrap(),
        format!("Draft after edit {}", koru_core::ANCHOR)
    );
}

/// A workspace holding one document, no store behind it.
fn holding() -> (koru_workspace::Workspace, DocumentId, NodeId) {
    let mut doc = WorkspaceDoc::create(WorkspaceId::new(), "Work").unwrap();
    let root = doc
        .insert(Parent::Root, Node::document("Plan").unwrap())
        .unwrap();
    let id = DocumentId::new();
    (
        koru_workspace::Workspace::holding_for_tests(doc, id),
        id,
        root,
    )
}

fn row(workspace: &mut koru_workspace::Workspace, root: NodeId, text: &str) -> NodeId {
    workspace
        .ws
        .insert(Parent::Node(root), Node::paragraph(text).unwrap())
        .unwrap()
}

fn only_run_attr(doc: &WorkspaceDoc, node: NodeId) -> koru_core::node::Attr {
    let read = doc.read(node).unwrap();
    let attrs: Vec<_> = read
        .content
        .attrs()
        .iter()
        .filter(|attr| attr.role == koru_core::attributes::ROLE_RUN)
        .cloned()
        .collect();
    assert_eq!(attrs.len(), 1, "exactly one run pill: {attrs:?}");
    attrs[0].clone()
}

#[test]
fn assignment_remove_rechecks_task_and_title_after_edits_preserves_duplicate_and_cannot_resurrect()
{
    let (mut workspace, document, root) = holding();
    let doc = &mut workspace.ws;
    let task = doc
        .insert(Parent::Node(root), Node::task("Budget").unwrap())
        .unwrap();
    for node in [task, root] {
        let thread = uuid::Uuid::new_v4();
        let mut pill = AssignmentPill {
            workspace: WorkspaceId::new(),
            document,
            node,
            thread,
            label: "Scout".into(),
            remove: None,
        };
        pill.apply(doc).unwrap();
        let attr = doc
            .read(node)
            .unwrap()
            .content
            .attrs()
            .iter()
            .find(|a| koru_core::attributes::assignment_thread(a) == Some(thread))
            .unwrap()
            .id;
        let duplicate = doc
            .insert_pill(
                node,
                0,
                &koru_core::attributes::bot_assignment(thread, "Linked"),
            )
            .unwrap();
        doc.insert_text(node, 0, "Revised ").unwrap();
        let before = doc.read(node).unwrap();
        pill.remove = Some(attr);
        pill.apply(doc).unwrap();
        let after = doc.read(node).unwrap();
        assert_eq!(
            after.content.as_text(),
            before
                .content
                .as_text()
                .unwrap()
                .strip_suffix(koru_core::ANCHOR)
        );
        assert_eq!(before.meta.done, after.meta.done);
        assert!(after.content.attrs().iter().any(|a| a.id == duplicate));
        let version = doc.version();
        assert!(pill.apply(doc).is_err());
        assert_eq!(doc.version(), version);
        pill.remove = Some(duplicate);
        pill.apply(doc).unwrap();
        let version = doc.version();
        assert!(pill.apply(doc).is_err());
        assert_eq!(doc.version(), version);
        assert!(
            doc.read(node)
                .unwrap()
                .content
                .attrs()
                .iter()
                .all(|a| koru_core::attributes::assignment_thread(a).is_none())
        );
    }
}

#[test]
fn assignment_appends_once_to_the_final_task_or_blob_without_changing_task_state() {
    let (mut workspace, document, root) = holding();
    let first = row(&mut workspace, root, "前");
    let task = workspace
        .ws
        .insert(Parent::Node(root), Node::task("Plan 🕘").unwrap())
        .unwrap();
    let blob = workspace
        .ws
        .insert(
            Parent::Node(root),
            Node::file("brief.pdf", BlobHash::new("b3", "abc"), "application/pdf").unwrap(),
        )
        .unwrap();
    for node in [task, blob] {
        let thread = uuid::Uuid::new_v4();
        let pill = AssignmentPill {
            remove: None,
            workspace: WorkspaceId::new(),
            document,
            node,
            thread,
            label: "CFO".into(),
        };
        pill.insert(&mut workspace.ws).unwrap();
        let version = workspace.ws.version();
        pill.insert(&mut workspace.ws).unwrap();
        assert_eq!(version, workspace.ws.version());
        let read = workspace.ws.read(node).unwrap();
        let ids: Vec<_> = read
            .content
            .attrs()
            .iter()
            .filter_map(koru_core::attributes::assignment_thread)
            .collect();
        assert_eq!(ids, [thread]);
        if node == task {
            assert_eq!(
                read.content.as_text().unwrap(),
                format!("Plan 🕘 {}", koru_core::ANCHOR)
            );
            assert!(!read.meta.done);
        } else {
            assert!(workspace.ws.runs(node).unwrap().is_empty());
        }
    }
    assert_eq!(
        workspace.ws.read(first).unwrap().content.as_text(),
        Some("前")
    );
}

/// **The crumb follows the origin.** The pill goes after what is written on
/// the row, with one space between, and nothing somebody typed is touched.
#[test]
fn the_pill_follows_the_text_it_was_delegated_from() {
    let (mut workspace, document, root) = holding();
    let node = row(&mut workspace, root, "Tidy the release notes");
    let run = DocumentId::new();

    serve(
        &mut workspace,
        &RunPill {
            document,
            node,
            run,
            label: "Delegated run".into(),
        },
    )
    .expect("the pill is written");

    let read = workspace.ws.read(node).unwrap();
    let text = read.content.as_text().unwrap();
    assert!(
        text.starts_with("Tidy the release notes "),
        "the words are untouched and the pill is after them: {text:?}"
    );
    let attr = only_run_attr(&workspace.ws, node);
    assert_eq!(
        attr.as_document_reference(),
        Some(DocumentReference::new(run))
    );
    assert_eq!(attr.label.as_deref(), Some("Delegated run"));
    // Anchored in the text, so it draws where the sentence puts it.
    let anchor = workspace
        .ws
        .runs(node)
        .unwrap()
        .into_iter()
        .find(|run| run.is_pill())
        .expect("the pill has an anchor");
    assert_eq!(anchor.pill, Some(attr.id));
}

/// An empty row gets no space it does not need.
#[test]
fn an_empty_row_gets_the_pill_and_no_padding() {
    let (mut workspace, document, root) = holding();
    let node = row(&mut workspace, root, "");
    serve(
        &mut workspace,
        &RunPill {
            document,
            node,
            run: DocumentId::new(),
            label: "Delegated run".into(),
        },
    )
    .unwrap();
    let read = workspace.ws.read(node).unwrap();
    assert!(
        !read.content.as_text().unwrap().starts_with(' '),
        "no leading space on an empty row"
    );
}

/// **A row with no text takes the record on the node itself** — a delegated
/// file, which is the shape P1.0 measured for a blob node.
#[test]
fn a_file_row_carries_the_pill_as_a_whole_node_attribute() {
    let (mut workspace, document, root) = holding();
    let node = workspace
        .ws
        .insert(
            Parent::Node(root),
            Node::file("brief.pdf", BlobHash::new("b3", "abc"), "application/pdf").unwrap(),
        )
        .unwrap();
    let run = DocumentId::new();
    serve(
        &mut workspace,
        &RunPill {
            document,
            node,
            run,
            label: "Delegated run".into(),
        },
    )
    .unwrap();
    let attr = only_run_attr(&workspace.ws, node);
    assert!(matches!(attr.value, AttrValue::Document(_)));
    assert_eq!(
        attr.as_document_reference(),
        Some(DocumentReference::new(run))
    );
    assert!(
        workspace.ws.runs(node).unwrap().is_empty(),
        "a blob has no text to anchor in"
    );
}

/// **Writing twice writes one pill.** A replayed answer, a retry, or two
/// windows racing must not leave a person with two crumbs for one run.
#[test]
fn the_same_run_is_never_written_twice() {
    let (mut workspace, document, root) = holding();
    let node = row(&mut workspace, root, "Tidy the release notes");
    let run = DocumentId::new();
    let pill = RunPill {
        document,
        node,
        run,
        label: "Delegated run".into(),
    };
    serve(&mut workspace, &pill).unwrap();
    let after_once = workspace.ws.read(node).unwrap();
    let text_once = after_once.content.as_text().unwrap().to_owned();

    serve(&mut workspace, &pill).unwrap();
    only_run_attr(&workspace.ws, node);
    assert_eq!(
        workspace.ws.read(node).unwrap().content.as_text().unwrap(),
        text_once,
        "nothing was added the second time"
    );
}

/// **Two runs on one row are two pills.** Delegating the same line twice is an
/// ordinary thing to do, and both records have to stand.
#[test]
fn two_runs_on_one_row_are_two_pills() {
    let (mut workspace, document, root) = holding();
    let node = row(&mut workspace, root, "Tidy the release notes");
    for _ in 0..2 {
        serve(
            &mut workspace,
            &RunPill {
                document,
                node,
                run: DocumentId::new(),
                label: "Delegated run".into(),
            },
        )
        .unwrap();
    }
    let read = workspace.ws.read(node).unwrap();
    let runs = read
        .content
        .attrs()
        .iter()
        .filter(|attr| attr.role == koru_core::attributes::ROLE_RUN)
        .count();
    assert_eq!(runs, 2);
    assert_eq!(
        workspace
            .ws
            .runs(node)
            .unwrap()
            .iter()
            .filter(|run| run.is_pill())
            .count(),
        2
    );
}

/// **The stored shape is the one P1.0 established and the maintainers approved**: the
/// open role, an `AttrValue::Document`, and the existing `"ref"` storage
/// token — so no content-schema bump rides in, and an older reader preserves
/// what it cannot type.
#[test]
fn what_is_written_is_the_approved_shape() {
    let run = DocumentId::new();
    let attr = RunPill {
        document: DocumentId::new(),
        node: NodeId::new(),
        run,
        label: "Delegated run".into(),
    }
    .attr();
    assert_eq!(attr.role, "koru.run");
    assert_eq!(attr.value.key(), "ref", "the existing storage token");
    assert_eq!(
        attr.value,
        AttrValue::Document(DocumentReference::new(run)),
        "the run, and no node inside it"
    );
    assert_eq!(
        koru_core::schema::SCHEMA_VERSION,
        5,
        "the pill needs no content-schema bump (5 is the callout's, not the pill's)"
    );
}

/// A row that has gone — trashed and emptied, or never there — refuses rather
/// than writing somewhere else. The run is real either way; the crumb is not
/// worth guessing at.
#[test]
fn a_row_that_is_not_there_refuses() {
    let (mut workspace, document, _) = holding();
    let outcome = serve(
        &mut workspace,
        &RunPill {
            document,
            node: NodeId::new(),
            run: DocumentId::new(),
            label: "Delegated run".into(),
        },
    );
    assert!(outcome.is_err());
}

// ------------------------------------------------ a chat's link to its origin

fn chat_pill(document: DocumentId, node: NodeId, chat: uuid::Uuid, label: &str) -> ChatOriginPill {
    ChatOriginPill {
        workspace: WorkspaceId::new(),
        document,
        node,
        chat,
        label: label.into(),
    }
}

fn chat_attrs(doc: &WorkspaceDoc, node: NodeId) -> Vec<koru_core::node::Attr> {
    doc.read(node)
        .unwrap()
        .content
        .attrs()
        .iter()
        .filter(|attr| attr.role == "koru.chat")
        .cloned()
        .collect()
}

/// **A chat's link goes after what the paragraph says**, one space between,
/// as one record under `koru.chat` carrying the chat's id and the label.
/// **Writing it twice writes it once**: a replayed acceptance, or a second
/// window that saw the same one, leaves the paragraph exactly as it is.
#[test]
fn a_chat_link_follows_its_paragraph_and_is_written_once() {
    let (mut workspace, document, root) = holding();
    let node = row(&mut workspace, root, "Check the vendor quotes");
    let empty = row(&mut workspace, root, "");
    let chat = uuid::Uuid::new_v4();

    let pill = chat_pill(document, node, chat, "Which one is cheapest?");
    pill.insert(&mut workspace.ws).unwrap();
    let version = workspace.ws.version();
    pill.insert(&mut workspace.ws).unwrap();
    assert_eq!(workspace.ws.version(), version, "written twice");
    assert_eq!(
        workspace.ws.read(node).unwrap().content.as_text().unwrap(),
        format!("Check the vendor quotes {}", koru_core::ANCHOR)
    );
    let attrs = chat_attrs(&workspace.ws, node);
    assert_eq!(attrs.len(), 1, "{attrs:?}");
    assert_eq!(attrs[0].value, AttrValue::Text(chat.to_string()));
    assert_eq!(attrs[0].label.as_deref(), Some("Which one is cheapest?"));
    assert_eq!(koru_core::attributes::chat_of(&attrs[0]), Some(chat));

    // A second chat started from the same paragraph is a second link.
    let other = uuid::Uuid::new_v4();
    chat_pill(document, node, other, "And the terms?")
        .insert(&mut workspace.ws)
        .unwrap();
    assert_eq!(chat_attrs(&workspace.ws, node).len(), 2);

    // An empty paragraph takes the link alone, with no space before it.
    chat_pill(document, empty, chat, "Which one is cheapest?")
        .insert(&mut workspace.ws)
        .unwrap();
    assert_eq!(
        workspace.ws.read(empty).unwrap().content.as_text().unwrap(),
        koru_core::ANCHOR.to_string()
    );

    // Whatever reaches the writer, the stored label is never empty and
    // never longer than a label may be.
    let long = row(&mut workspace, root, "Long");
    chat_pill(document, long, uuid::Uuid::new_v4(), &"word ".repeat(60))
        .insert(&mut workspace.ws)
        .unwrap();
    let stored = chat_attrs(&workspace.ws, long).remove(0).label.unwrap();
    assert_eq!(stored.chars().count(), 96);
    let blank = row(&mut workspace, root, "Blank");
    chat_pill(document, blank, uuid::Uuid::new_v4(), "  ")
        .insert(&mut workspace.ws)
        .unwrap();
    let stored = chat_attrs(&workspace.ws, blank).remove(0).label.unwrap();
    assert!(!stored.trim().is_empty());
}

/// **A link never brings a deleted paragraph back, and never writes to a
/// page this build may only read.** Both are refused before anything is
/// written; a paragraph restored from the trash takes the link then.
#[test]
fn a_chat_link_is_refused_by_a_binned_paragraph_and_a_page_from_a_newer_build() {
    let (mut workspace, document, root) = holding();
    let node = row(&mut workspace, root, "Draft");
    let pill = chat_pill(document, node, uuid::Uuid::new_v4(), "Chat");
    workspace.ws.enable_undo();
    workspace.ws.trash(node, 1, None).unwrap();
    let version = workspace.ws.version();
    assert!(pill.insert(&mut workspace.ws).is_err());
    assert_eq!(workspace.ws.version(), version, "a refusal wrote something");
    assert!(chat_attrs(&workspace.ws, node).is_empty());
    assert!(workspace.ws.undo().unwrap());
    pill.insert(&mut workspace.ws).unwrap();
    assert_eq!(chat_attrs(&workspace.ws, node).len(), 1);

    let (mut newer, document, root) = holding();
    let node = row(&mut newer, root, "Draft");
    newer
        .ws
        .doc()
        .get_map("meta")
        .insert("schema_version", koru_core::schema::SCHEMA_VERSION + 1)
        .unwrap();
    newer.ws.doc().commit();
    assert!(!newer.ws.compatibility().writable());
    let version = newer.ws.version();
    assert!(
        chat_pill(document, node, uuid::Uuid::new_v4(), "Chat")
            .insert(&mut newer.ws)
            .is_err()
    );
    assert_eq!(newer.ws.version(), version);
    assert_eq!(
        newer.ws.read(node).unwrap().content.as_text(),
        Some("Draft")
    );
}

/// **The assignment observer hears about assignments only.** Both kinds of
/// link share one writer, and both fail here (there is no store behind the
/// factory): the assignment's failure is handed back so its window can keep
/// the link pending, the chat's is logged and nothing is handed back — there
/// is nothing for `assignment_written` to be told.
#[test]
fn a_chat_links_outcome_never_reaches_the_assignment_observer() {
    let factory: koru_workspace::store::ClientFactory = std::sync::Arc::new(|| {
        Err(koru_store_core::Error::new(
            koru_store_core::Code::StorageFailed,
            "no store in this test",
        ))
    });
    let (_workspace, document, root) = holding();
    let chat = OriginJob::Chat(chat_pill(document, root, uuid::Uuid::new_v4(), "Chat"));
    assert!(chat.run(factory.clone()).is_none());

    let thread = uuid::Uuid::new_v4();
    let assignment = OriginJob::Assignment(AssignmentPill {
        remove: None,
        workspace: WorkspaceId::new(),
        document,
        node: root,
        thread,
        label: "CFO".into(),
    });
    let (pill, result) = assignment.run(factory).expect("reported");
    assert_eq!(pill.thread, thread);
    assert_eq!(result, Err(koru_store_core::Code::StorageFailed));
}
