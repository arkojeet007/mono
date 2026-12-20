// SPDX-License-Identifier: MPL-2.0

//! What was pasted into the Launcher, saved into a real Store.

use koru_core::node::Content as Words;
use koru_core::{Kind, NodeId};
use koru_workspace::pasted::{self, Content, Failure, ImportWarningCode, Into, Saved};

use super::*;

const FILES: Into = Into::Files { note: None };

fn picture() -> Content {
    Content::Picture {
        png: b"a picture".to_vec(),
        width: 4,
        height: 3,
        name: "screenshot.png".into(),
    }
}

fn a_document(title: &str) -> (DocumentId, Into) {
    let id = DocumentId::new();
    let title = title.into();
    (id, Into::Document { id, title })
}

fn a_task(title: &str) -> Into {
    Into::Task {
        id: NodeId::new(),
        title: title.into(),
        due: None,
        list: Some("not-a-list".into()),
        priority: None,
    }
}

impl Desk {
    fn paste(&self, content: &Content, into: &Into) -> Result<Saved, Failure> {
        pasted::save(
            &self.connect,
            self.workspace,
            content,
            into,
            &AtomicBool::new(false),
        )
    }

    /// The names of the files in the workspace.
    fn files(&self) -> Vec<String> {
        let client = (self.direct)().unwrap();
        let mut names: Vec<_> = client
            .store()
            .documents(self.workspace)
            .unwrap()
            .into_iter()
            .filter(|entry| entry.kind == koru_core::explore::KIND_FILE)
            .map(|entry| entry.title)
            .collect();
        names.sort();
        names
    }

    /// What stands under the title of a document, as kinds and words.
    fn rows(&self, id: DocumentId) -> Vec<(Kind, String)> {
        let client = (self.direct)().unwrap();
        let snapshot = client.store().snapshot(self.workspace, id).unwrap();
        let doc = WorkspaceDoc::from_snapshot(&snapshot).unwrap();
        let root = doc.children(Parent::Root).unwrap()[0];
        under(&doc, root)
    }

    fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.root.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }
}

fn under(doc: &WorkspaceDoc, node: NodeId) -> Vec<(Kind, String)> {
    doc.children(Parent::Node(node))
        .unwrap()
        .into_iter()
        .map(|row| {
            let row = doc.read(row).unwrap();
            let words = match &row.content {
                Words::Text { attrs, .. } if !attrs.is_empty() => {
                    format!("[{}]", attrs[0].label.clone().unwrap_or_default())
                }
                content => content.as_text().unwrap_or_default().to_owned(),
            };
            (row.kind, words)
        })
        .collect()
}

#[test]
fn a_picture_becomes_a_file_a_document_and_a_task() {
    let desk = Desk::new();
    let saved = desk.paste(&picture(), &FILES).unwrap();
    assert_eq!(saved.files[0].1, "screenshot.png");
    assert_eq!(desk.files(), ["screenshot.png"]);

    let (id, into) = a_document("From the meeting");
    desk.paste(&picture(), &into).unwrap();
    let rows = desk.rows(id);
    assert_eq!(rows[0].0, Kind::Image);
    assert_eq!(rows[1], (Kind::Paragraph, String::new()));

    let saved = desk.paste(&picture(), &a_task("Fix this")).unwrap();
    assert_eq!(desk.titles(), ["Fix this"]);
    assert_eq!(saved.list, None, "a list that is gone is the Inbox");
    let doc = desk.document().unwrap();
    assert_eq!(under(&doc, saved.task.unwrap().node())[0].0, Kind::Image);
    assert_eq!(desk.files().len(), 1, "a picture in a page is no file");
}

#[test]
fn a_file_is_stored_once_and_attached_by_reference() {
    let desk = Desk::new();
    let files = Content::Files(vec![desk.file("contract.pdf", b"words")]);
    let first = desk.paste(&files, &FILES).unwrap();
    let (id, into) = a_document("contract.pdf");
    let second = desk.paste(&files, &into).unwrap();
    assert_eq!(first.files, second.files, "the file it had already");
    assert_eq!(desk.files(), ["contract.pdf"]);
    assert_eq!(desk.rows(id)[0], (Kind::Paragraph, "[contract.pdf]".into()));

    let saved = desk.paste(&files, &a_task("Sign it")).unwrap();
    let doc = desk.document().unwrap();
    let rows = under(&doc, saved.task.unwrap().node());
    assert_eq!(rows, [(Kind::Paragraph, "[contract.pdf]".into())]);
}

#[test]
fn text_becomes_the_body_without_saying_the_title_twice() {
    let desk = Desk::new();
    let text = Content::Text("# Plan\n\nfirst\n\n- one\n- two\n".into());
    let (id, into) = a_document("Plan");
    desk.paste(&text, &into).unwrap();
    let rows = desk.rows(id);
    assert_eq!(rows[0], (Kind::Paragraph, "first".into()));
    assert_eq!(rows[1].0, Kind::ListBlock);
    assert_eq!(rows.len(), 2);

    let saved = desk.paste(&text, &a_task("Read the plan")).unwrap();
    let doc = desk.document().unwrap();
    let rows = under(&doc, saved.task.unwrap().node());
    assert_eq!(rows[0].1, "Plan");
    assert_eq!(desk.titles(), ["Read the plan"]);
}

/// What was said about a file is on the file.
#[test]
fn a_note_on_a_file_is_the_note_that_file_carries() {
    let desk = Desk::new();
    let into = |words: &str| Into::Files {
        note: Some((NodeId::new(), words.into())),
    };
    desk.paste(&picture(), &into("From the meeting")).unwrap();
    desk.paste(&picture(), &into("Ask about the logo")).unwrap();
    assert_eq!(desk.files(), ["screenshot.png"]);
    let client = (desk.direct)().unwrap();
    let documents = client.store().documents(desk.workspace).unwrap();
    let note = documents.iter().find_map(|entry| entry.note).unwrap();
    let words: Vec<_> = desk
        .rows(note)
        .into_iter()
        .map(|(_, words)| words)
        .collect();
    assert_eq!(words, ["From the meeting", "Ask about the logo"]);
}

/// The good ones are stored, and the others are named.
#[test]
fn one_bad_file_does_not_keep_the_others_out() {
    let desk = Desk::new();
    let folder = desk.root.path().join("Holiday");
    std::fs::create_dir(&folder).unwrap();
    let files = Content::Files(vec![folder.clone(), desk.file("kept.txt", b"kept")]);
    let saved = desk.paste(&files, &FILES).unwrap();
    assert_eq!(desk.files(), ["kept.txt"]);
    assert_eq!(saved.refused.len(), 1);
    assert_eq!(saved.refused[0].arguments, ["Holiday"]);

    let Err(Failure::Refused(refused)) = desk.paste(&Content::Files(vec![folder]), &FILES) else {
        panic!("a folder is no file");
    };
    let code = refused[0].code;
    assert_eq!(code, Some(ImportWarningCode::FileIsNotRegularFile));
}

/// **The Store did it and nobody heard.** Asking again makes no second one.
#[test]
fn a_lost_answer_makes_no_second_file_document_or_task() {
    for into in [FILES, a_document("Contract").1, a_task("Sign it")] {
        let desk = Desk::new();
        *desk.wire.lose.lock().unwrap() = Some("/documents HTTP");
        let files = Content::Files(vec![desk.file("contract.pdf", b"words")]);
        desk.paste(&files, &into).unwrap();
        assert_eq!(desk.files(), ["contract.pdf"]);
        let client = (desk.direct)().unwrap();
        let documents = client.store().documents(desk.workspace).unwrap();
        let expected = if into == FILES { 1 } else { 2 };
        assert_eq!(documents.len(), expected);
        if matches!(into, Into::Task { .. }) {
            assert_eq!(desk.titles(), ["Sign it"]);
        }
    }
}

/// It waits for a Store that is still starting, and stops when asked to.
#[test]
fn it_waits_for_the_store_until_it_is_stopped() {
    let desk = Arc::new(Desk::new());
    desk.wire.cut.store(true, Ordering::Relaxed);
    let stop = Arc::new(AtomicBool::new(false));
    let saving = {
        let (desk, stop) = (desk.clone(), stop.clone());
        std::thread::spawn(move || {
            pasted::save(&desk.connect, desk.workspace, &picture(), &FILES, &stop)
        })
    };
    std::thread::sleep(Duration::from_millis(300));
    assert!(!saving.is_finished());
    stop.store(true, Ordering::Relaxed);
    assert!(matches!(saving.join().unwrap(), Err(Failure::Stopped)));
    desk.wire.cut.store(false, Ordering::Relaxed);
    assert!(desk.files().is_empty());
    desk.paste(&picture(), &FILES).unwrap();
    assert_eq!(desk.files(), ["screenshot.png"]);
}
