// SPDX-License-Identifier: MPL-2.0

//! **The four inline objects' stored names, held still.**
//!
//! A chat, a Bot, a project and a terminal session are each one attribute
//! record under an open role (`docs/architecture/DATAMODEL.md`,
//! ADR-000-objectlinks): the id as text under the existing `"text"` storage
//! token, with a readable label. These tests spell each role as a literal,
//! the way `run_pill.rs` does, because their job is to hold the *stored*
//! name still: a test that read the constant would follow a rename that must
//! never happen.

use koru_core::attributes::{self, ObjectKind};
use koru_core::node::{Attr, AttrValue, Node};
use koru_core::schema::{Parent, WorkspaceDoc};
use koru_core::{NodeId, WorkspaceId};

const ROLE_CHAT: &str = "koru.chat";
const ROLE_BOT: &str = "koru.bot";
const ROLE_PROJECT: &str = "koru.project";
const ROLE_SESSION: &str = "koru.session";

/// A role this build does not know, written by the same encoder.
const ROLE_AN_OLDER_BUILD_DOES_NOT_KNOW: &str = "koru.notyetinvented";

const ID: &str = "0b8f6f0e-3c5e-4d0a-9a51-7d5b7c1f2a11";

fn a_paragraph(text: &str) -> (WorkspaceDoc, NodeId) {
    let mut ws = WorkspaceDoc::create(WorkspaceId::new(), "acme").unwrap();
    let root = ws
        .insert(Parent::Root, Node::document("Plan").unwrap())
        .unwrap();
    let line = ws
        .insert(Parent::Node(root), Node::paragraph(text).unwrap())
        .unwrap();
    (ws, line)
}

fn only_attr(ws: &WorkspaceDoc, node: NodeId) -> Attr {
    let read = ws.read(node).unwrap();
    let attrs = read.content.attrs();
    assert_eq!(attrs.len(), 1, "exactly one attribute: {attrs:?}");
    attrs[0].clone()
}

/// Write `attr` as a pill at the end of a paragraph, take it through a
/// snapshot, and hand back what an opened replica reads — having checked the
/// anchor survived and that reading wrote nothing.
fn through_a_snapshot(attr: &Attr) -> Attr {
    let (mut ws, line) = a_paragraph("Ask about the quotes ");
    ws.insert_pill(line, "Ask about the quotes ".len(), attr)
        .unwrap();
    assert_eq!(attr.value.key(), "text", "the existing storage token");
    let bytes = ws.export_snapshot().unwrap();
    let opened = WorkspaceDoc::from_snapshot(&bytes).unwrap();
    let runs = opened.runs(line).unwrap();
    let anchor = runs
        .iter()
        .find(|run| run.is_pill())
        .expect("the anchor survives");
    assert_eq!(anchor.pill, Some(attr.id));
    assert_eq!(
        opened.export_snapshot().unwrap(),
        bytes,
        "reading performed a write"
    );
    only_attr(&opened, line)
}

fn assert_stored(read: &Attr, role: &str, kind: ObjectKind, label: &str) {
    assert_eq!(read.role, role);
    assert_eq!(read.value, AttrValue::Text(ID.into()));
    assert_eq!(read.label.as_deref(), Some(label));
    assert_eq!(attributes::object_target(read), Some((kind, ID)));
}

#[test]
fn a_chat_object_is_stored_under_koru_chat_and_reads_back() {
    let chat = uuid::Uuid::parse_str(ID).unwrap();
    let attr = attributes::chat_object(chat, "Compare the vendor quotes", "Chat");
    assert_eq!(attr.role, ROLE_CHAT);
    let read = through_a_snapshot(&attr);
    assert_stored(
        &read,
        ROLE_CHAT,
        ObjectKind::Chat,
        "Compare the vendor quotes",
    );
    assert_eq!(attributes::chat_of(&read), Some(chat));
    assert_eq!(attributes::bot_of(&read), None);
    // A Bot conversation is another role, and this one never reads as it.
    assert_eq!(attributes::assignment_thread(&read), None);
}

#[test]
fn a_bot_object_is_stored_under_koru_bot_and_reads_back() {
    let bot = uuid::Uuid::parse_str(ID).unwrap();
    let attr = attributes::bot_object(bot, "CFO", "Bot");
    assert_eq!(attr.role, ROLE_BOT);
    let read = through_a_snapshot(&attr);
    assert_stored(&read, ROLE_BOT, ObjectKind::Bot, "CFO");
    assert_eq!(attributes::bot_of(&read), Some(bot));
    assert_eq!(attributes::chat_of(&read), None);
}

#[test]
fn a_project_object_is_stored_under_koru_project_and_reads_back() {
    let attr = attributes::project_object(ID, "koru-mono", "Project");
    assert_eq!(attr.role, ROLE_PROJECT);
    let read = through_a_snapshot(&attr);
    assert_stored(&read, ROLE_PROJECT, ObjectKind::Project, "koru-mono");
}

#[test]
fn a_session_object_is_stored_under_koru_session_and_reads_back() {
    let attr = attributes::session_object(ID, "PowerShell", "Terminal");
    assert_eq!(attr.role, ROLE_SESSION);
    let read = through_a_snapshot(&attr);
    assert_stored(&read, ROLE_SESSION, ObjectKind::Session, "PowerShell");
}

/// **A reader that does not know a role preserves the record and names no
/// target for it.** The record is written by the same encoder as the four
/// objects', so reading it is reading one of them through the branch an
/// older build takes: the role, the id and the label all come back.
#[test]
fn an_unknown_role_is_preserved_and_names_no_object() {
    let attr = Attr::labelled(
        ROLE_AN_OLDER_BUILD_DOES_NOT_KNOW,
        AttrValue::Text(ID.into()),
        "Something newer",
    );
    let read = through_a_snapshot(&attr);
    assert_eq!(read.role, ROLE_AN_OLDER_BUILD_DOES_NOT_KNOW);
    assert_eq!(read.value, AttrValue::Text(ID.into()));
    assert_eq!(read.label.as_deref(), Some("Something newer"));
    assert_eq!(attributes::object_target(&read), None);
    assert_eq!(ObjectKind::of_role(&read.role), None);
}

#[test]
fn every_kind_has_one_role_and_reads_itself_back_from_it() {
    let roles = [ROLE_CHAT, ROLE_BOT, ROLE_PROJECT, ROLE_SESSION];
    for (kind, role) in ObjectKind::ALL.into_iter().zip(roles) {
        assert_eq!(kind.role(), role);
        assert_eq!(ObjectKind::of_role(role), Some(kind));
    }
    // The Bot conversation's role is not one of them.
    assert_eq!(ObjectKind::of_role("koru.bot.assignment"), None);
}

/// A label of 200 CJK characters comes back as 96 whole characters, not 96
/// bytes (which would be 32 of them) and never a split one.
#[test]
fn a_cjk_label_is_cut_to_ninety_six_whole_characters() {
    let name: String = std::iter::repeat_n('供', 200).collect();
    let attr = attributes::chat_object(uuid::Uuid::parse_str(ID).unwrap(), &name, "Chat");
    let label = through_a_snapshot(&attr).label.unwrap();
    assert_eq!(label.chars().count(), 96);
    assert!(label.chars().all(|c| c == '供'));
    assert_eq!(label.len(), 96 * '供'.len_utf8());
}

/// The same for 200 Arabic letters.
#[test]
fn an_arabic_label_is_cut_to_ninety_six_whole_characters() {
    let name: String = std::iter::repeat_n('ع', 200).collect();
    let attr = attributes::project_object(ID, &name, "Project");
    let label = through_a_snapshot(&attr).label.unwrap();
    assert_eq!(label.chars().count(), 96);
    assert!(label.chars().all(|c| c == 'ع'));
}

/// **A label is never stored empty**: a blank name takes the kind word the
/// writer passed, and a writer that passed none still stores a word.
#[test]
fn a_blank_name_stores_the_kind_word_and_never_nothing() {
    for kind in ObjectKind::ALL {
        let localized = attributes::object(kind, ID, "  \n ", "Unterhaltung");
        assert_eq!(localized.label.as_deref(), Some("Unterhaltung"));
        let bare = attributes::object(kind, ID, "", "   ");
        let label = bare.label.as_deref().unwrap();
        assert!(!label.trim().is_empty(), "{kind:?} stored an empty label");
    }
}

/// A name with line breaks is stored on one line: an inline object sits in a
/// sentence, and the phones draw the stored label as it is.
#[test]
fn a_label_is_stored_on_one_line() {
    let attr = attributes::chat_object(
        uuid::Uuid::parse_str(ID).unwrap(),
        "Compare the quotes\n\nand   pick one",
        "Chat",
    );
    assert_eq!(
        attr.label.as_deref(),
        Some("Compare the quotes and pick one")
    );
}

/// A record of one of the four roles that holds no id names no target: a
/// reader never guesses one.
#[test]
fn a_record_without_an_id_names_no_object() {
    let blank = Attr::labelled(ROLE_CHAT, AttrValue::Text("  ".into()), "Chat");
    assert_eq!(attributes::object_target(&blank), None);
    let not_an_id = Attr::labelled(ROLE_CHAT, AttrValue::Text("not-a-uuid".into()), "Chat");
    assert_eq!(attributes::chat_of(&not_an_id), None);
    let number = Attr::labelled(ROLE_PROJECT, AttrValue::Number(4.0), "Project");
    assert_eq!(attributes::object_target(&number), None);
}
