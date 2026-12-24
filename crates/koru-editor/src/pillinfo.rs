// SPDX-License-Identifier: MPL-2.0

//! Resolving an attribute into the pill that shows it.
//!
//! Separate from [`koru_draw::pill`], which holds the palette and the shapes:
//! *how* a pill looks is the window layer's, but *what this attribute is* means
//! reading the document, and the window layer must not.
//!
//! That is not a stylistic split — `koru-draw` does not depend on `koru-core`,
//! so the compiler will not let this code back in.

use koru_core::attributes::ObjectKind;
use koru_core::node::{Attr, AttrValue, Kind};
use koru_core::schema::WorkspaceDoc;
use koru_core::{AttrId, DocRef, ResolvedRef};
use koru_draw::pill::{ObjectGlyph, PillInfo, PillKind};

/// Format a date the way the picker labelled it: `Aug 2`.
pub fn date_label(d: chrono::NaiveDate) -> String {
    use chrono::Datelike;
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    format!("{} {}", MONTHS[(d.month() as usize - 1).min(11)], d.day())
}

/// Resolve one attribute into its drawable form.
///
/// The kind comes from the *value*, not the role, so a new role like "reviewer"
/// renders as a contact pill without any change here.
/// The document half of a caption key.
///
/// A document pill keys on `"{document}"`; a deep link keys on
/// `"{document}#{node}"`. Anything asked about the *document* — whether it is
/// in the bin, what it is called — wants this half of either.
pub fn document_of(key: &str) -> &str {
    key.split('#').next().unwrap_or(key)
}

/// The caption key for a document pill, with or without a block target.
pub fn entity_key(document: &str, node: Option<&str>) -> String {
    match node {
        Some(node) => format!("{document}#{node}"),
        None => document.to_owned(),
    }
}

/// Namespace a schedule identity away from document ids in the shared local
/// caption cache.
pub fn schedule_entity_key(schedule: &str) -> String {
    format!("schedule:{schedule}")
}

/// **The key an inline object's live name and state are pushed under**
/// ([`crate::Editing::set_object_pills`]): `chat:{id}`, `project:{id}`,
/// `session:{id}`, namespaced like [`schedule_entity_key`] so no id of one
/// kind can answer for another in the shared caption cache.
///
/// **A Bot's key is its bare id**, exactly what a `koru.bot` record has
/// always answered: the chat composer parses that field as a UUID to draw a
/// Bot chip's face and to open a clicked one, and it must not learn a prefix.
pub fn object_entity_key(kind: ObjectKind, id: &str) -> String {
    match kind {
        ObjectKind::Chat => format!("chat:{id}"),
        ObjectKind::Bot => id.to_owned(),
        ObjectKind::Project => format!("project:{id}"),
        ObjectKind::Session => format!("session:{id}"),
    }
}

/// The id inside a key [`object_entity_key`] made for `kind`; `None` when
/// the key is another kind's.
pub fn object_id_in_key(kind: ObjectKind, key: &str) -> Option<&str> {
    match kind {
        ObjectKind::Chat => key.strip_prefix("chat:"),
        ObjectKind::Bot => Some(key),
        ObjectKind::Project => key.strip_prefix("project:"),
        ObjectKind::Session => key.strip_prefix("session:"),
    }
}

/// What an object's kind is called, in the person's language: *Chat*, *Bot*,
/// *Project*, *Terminal*. The word a writer stores when the thing has no
/// name, and the kind a screen reader hears before the name.
pub fn object_kind_word(kind: ObjectKind) -> &'static str {
    use koru_i18n::Key;
    koru_i18n::t(
        koru_i18n::current(),
        match kind {
            ObjectKind::Chat => Key::ObjectKindChat,
            ObjectKind::Bot => Key::ObjectKindBot,
            ObjectKind::Project => Key::ObjectKindProject,
            ObjectKind::Session => Key::ObjectKindTerminal,
        },
    )
}

/// A Bot's caption: `@` and its name. **The one place the `@` is added** —
/// the stored label and the name the window pushes are both bare, so it can
/// never be doubled.
pub fn bot_label(name: &str) -> String {
    format!("@{name}")
}

/// **What the window knows about one inline object right now**, pushed under
/// the object's entity key ([`object_entity_key`]). Nothing here is stored:
/// the document holds an id and a label, and this is this device's view of
/// what the id names.
///
/// An object the window has **not heard about** is simply absent from the
/// map and keeps drawing what it draws. An entry is a definite answer.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct ObjectPresentation {
    /// The thing's current name, bare (a Bot's without its `@`). `None`
    /// keeps the caption already drawn — the stored label, for an object
    /// this device knows only by its id.
    pub name: Option<String>,
    /// A definite answer says this device does not have it: drawn dimmed.
    pub unavailable: bool,
    /// A Bot's current avatar choice. `None` for every other kind, and for a
    /// Bot whose face the window has not resolved.
    pub face: Option<u8>,
}

/// The kind of object a drawn pill is, if it is one of the four — read back
/// from the pill's kind and its entity key, which is what the retained
/// layout holds once the attribute has been resolved.
pub fn object_kind_of(info: &PillInfo) -> Option<ObjectKind> {
    match info.kind {
        PillKind::Object(ObjectGlyph::Chat) => Some(ObjectKind::Chat),
        PillKind::Object(ObjectGlyph::Project) => Some(ObjectKind::Project),
        PillKind::Object(ObjectGlyph::Terminal) => Some(ObjectKind::Session),
        PillKind::Bot(_) => Some(ObjectKind::Bot),
        _ => None,
    }
}

/// **An inline object's name as a screen reader says it**: the kind and the
/// name from one translated pattern (*Chat, Pricing objections*), so the
/// word order and the separator are the translator's. A Bot's caption drops
/// the `@` it is drawn with: the kind word already says what it is.
pub fn object_spoken_name(kind: ObjectKind, label: &str) -> String {
    let name = match kind {
        ObjectKind::Bot => label.strip_prefix('@').unwrap_or(label),
        _ => label,
    };
    let word = object_kind_word(kind);
    // An object that was never given a name is captioned with its kind;
    // said once, not twice.
    if name.trim().is_empty() || name == word {
        return word.to_owned();
    }
    koru_i18n::fill(
        koru_i18n::t(koru_i18n::current(), koru_i18n::Key::ObjectNamePattern),
        &[word, name],
    )
}

/// The caption a run pill falls back to when the record carries no label —
/// which the writer never leaves empty, so this is the belt to
/// `Attr::labelled`'s braces. Not localized on purpose: the localized label is
/// the one the writer stored, and this is the shape of a record that has none.
const RUN_WITHOUT_A_LABEL: &str = "Run";
const SCHEDULE_WITHOUT_A_LABEL: &str = "Routine";
/// The same belt for a folder kept on disk: its writer stores the name.
const FOLDER_WITHOUT_A_LABEL: &str = "Folder";

/// The caption key of a pill for a folder kept on disk, away from document
/// ids in the shared local caption cache: `directory:` and the id the pill
/// carries.
pub fn directory_entity_key(folder: &str) -> String {
    format!("{DIRECTORY_KEY}{folder}")
}

/// Whether a caption key is a folder kept on disk's.
pub fn is_directory_key(key: &str) -> bool {
    key.starts_with(DIRECTORY_KEY)
}

const DIRECTORY_KEY: &str = "directory:";
/// The same belt for a mention: its writer always stores the name.
const MENTION_WITHOUT_A_LABEL: &str = "bot";

/// How many characters of a quoted passage its chip shows before the `…`.
const QUOTE_LABEL_CHARS: usize = 24;

/// A quote chip's caption: the passage's start, on one line, in quotation
/// marks — `"g work, so "worksp…"`. The passage itself stays whole in the
/// record; this is only what the chip shows.
pub fn quote_label(passage: &str) -> String {
    let one_line = passage.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = one_line.chars();
    let head: String = chars.by_ref().take(QUOTE_LABEL_CHARS).collect();
    if chars.next().is_some() {
        format!("\"{}\u{2026}\"", head.trim_end())
    } else {
        format!("\"{head}\"")
    }
}

pub fn info_for(ws: &WorkspaceDoc, attr: &Attr) -> PillInfo {
    // **A quote in the chat's composer** (koru-ai D88), keyed on its role as
    // a run is: a `Text` record would otherwise read as a document caption.
    if attr.role == koru_core::attributes::ROLE_QUOTE {
        let passage = match &attr.value {
            AttrValue::Text(passage) => passage.as_str(),
            _ => "",
        };
        return PillInfo {
            kind: PillKind::Quote,
            label: quote_label(passage),
            dangling: false,
            trashed: false,
            url: None,
            entity: None,
        };
    }
    // **A skill in the chat's composer** (koru-ai D121), keyed on its role:
    // captioned by its label, the name the agent shows, else `$name`.
    if attr.role == koru_core::attributes::ROLE_SKILL {
        let name = match &attr.value {
            AttrValue::Text(name) => name.as_str(),
            _ => "",
        };
        return PillInfo {
            kind: PillKind::Skill,
            label: attr
                .label
                .clone()
                .filter(|label| !label.is_empty())
                .unwrap_or_else(|| format!("${name}")),
            dangling: false,
            trashed: false,
            url: None,
            entity: None,
        };
    }
    // **A command in the chat's composer** (picked under `/`), drawn with the
    // same tool/wrench pill as a skill rather than falling through to
    // `PillKind::Document`.
    if attr.role == koru_core::attributes::ROLE_COMMAND {
        let name = match &attr.value {
            AttrValue::Text(name) => name.as_str(),
            _ => "",
        };
        return PillInfo {
            kind: PillKind::Skill,
            label: attr
                .label
                .clone()
                .filter(|label| !label.is_empty())
                .unwrap_or_else(|| format!("/{name}")),
            dangling: false,
            trashed: false,
            url: None,
            entity: None,
        };
    }
    if let Some(thread) = koru_core::attributes::assignment_thread(attr) {
        return PillInfo {
            kind: PillKind::Assignment(0.into(), koru_draw::pill::AssignmentMark::None),
            label: attr
                .label
                .clone()
                .filter(|label| !label.is_empty())
                .unwrap_or_else(|| MENTION_WITHOUT_A_LABEL.to_owned()),
            dangling: false,
            trashed: false,
            url: None,
            entity: Some(format!("assignment:{thread}")),
        };
    }
    // **A chat, a project or a terminal session** (ADR-000-objectlinks),
    // keyed on its role: its id is text, which would otherwise read as a
    // document's caption. It draws the label its writer stored until the
    // window pushes the live name under the same entity key, and **an object
    // this device has not heard about is not a broken one** — `dangling`
    // stays false, the run pill's rule — because the thing may live in
    // another profile or on another device. A record of one of these roles
    // with no id names nothing and falls through to an ordinary text pill.
    if let Some((kind, id)) = koru_core::attributes::object_target(attr)
        && let Some(glyph) = match kind {
            ObjectKind::Chat => Some(ObjectGlyph::Chat),
            ObjectKind::Project => Some(ObjectGlyph::Project),
            ObjectKind::Session => Some(ObjectGlyph::Terminal),
            // A Bot wears its face: the arm below.
            ObjectKind::Bot => None,
        }
    {
        return PillInfo {
            kind: PillKind::Object(glyph),
            label: attr
                .label
                .as_deref()
                .map(str::trim)
                .filter(|label| !label.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| object_kind_word(kind).to_owned()),
            dangling: false,
            trashed: false,
            url: None,
            entity: Some(object_entity_key(kind, id)),
        };
    }
    // A Bot named inline carries the Bot id, not a thread id: a mention in a
    // composer, or a link to the Bot in a document.
    if attr.role == koru_core::attributes::ROLE_BOT {
        let name = attr
            .label
            .as_deref()
            .map(str::trim)
            .filter(|label| !label.is_empty())
            .unwrap_or(MENTION_WITHOUT_A_LABEL);
        return PillInfo {
            kind: PillKind::Bot(0),
            label: bot_label(name),
            dangling: false,
            trashed: false,
            url: None,
            entity: match &attr.value {
                AttrValue::Text(id) => Some(id.clone()),
                _ => None,
            },
        };
    }
    // **A folder kept on disk**, keyed on its role. The record is an id only
    // this device can read, so the pill is unavailable — dimmed, its name
    // kept — until the host says the id names a folder it can reach
    // ([`mark_folders`]). On another device that never happens, which is the
    // honest picture there.
    if attr.role == koru_core::attributes::ROLE_DIRECTORY_FOLDER {
        let folder = match &attr.value {
            AttrValue::Text(folder) if !folder.is_empty() => Some(folder.as_str()),
            _ => None,
        };
        return PillInfo {
            kind: PillKind::Folder(koru_draw::pill::FolderTint::PLAIN),
            label: attr
                .label
                .clone()
                .filter(|label| !label.is_empty())
                .unwrap_or_else(|| FOLDER_WITHOUT_A_LABEL.to_owned()),
            dangling: true,
            trashed: false,
            url: None,
            entity: folder.map(directory_entity_key),
        };
    }
    if attr.role == koru_core::attributes::ROLE_SCHEDULE {
        let schedule = match &attr.value {
            AttrValue::Text(schedule) => Some(schedule.as_str()),
            _ => None,
        };
        return PillInfo {
            kind: PillKind::Schedule,
            label: attr
                .label
                .clone()
                .filter(|label| !label.is_empty())
                .unwrap_or_else(|| SCHEDULE_WITHOUT_A_LABEL.to_owned()),
            dangling: false,
            trashed: false,
            url: None,
            entity: schedule.map(schedule_entity_key),
        };
    }
    // **A run pill is keyed on its role**, the way an attachment is. What it
    // points at is a Run document — a document with no node tree, which this
    // renderer cannot inspect and must never draw as an ordinary page.
    //
    // Its caption is the short label the delegating gesture wrote, until the
    // host resolves the run's state off the window thread and pushes a fresh
    // one through `set_entity_titles` under the same entity key. **An
    // unresolved run is not a broken one** — `dangling` stays false — because
    // the run may be executing on a device this one has not heard from yet,
    // and a pill that reads as broken while the work is under way is a lie.
    if attr.role == koru_core::attributes::ROLE_RUN {
        let run = match &attr.value {
            AttrValue::Document(reference) => Some(reference.document),
            // A build whose reader does not normalize the role hands the same
            // record back homed at the run (P1.0 §3.2). Both are read here, so
            // this renderer does not depend on which reader it sits behind.
            AttrValue::Ref(reference) => match reference.home {
                Some(DocRef::Document(document)) => Some(document),
                Some(DocRef::DocumentAt { document, .. }) => Some(document),
                _ => None,
            },
            _ => None,
        };
        return PillInfo {
            kind: PillKind::Run,
            label: attr
                .label
                .clone()
                .filter(|label| !label.is_empty())
                .unwrap_or_else(|| RUN_WITHOUT_A_LABEL.to_owned()),
            dangling: false,
            trashed: false,
            url: None,
            entity: run.map(|run| run.to_storage()),
        };
    }
    match &attr.value {
        AttrValue::Date(d) => PillInfo {
            kind: PillKind::Date,
            label: attr.label.clone().unwrap_or_else(|| date_label(d.date())),
            dangling: false,
            trashed: false,
            url: None,
            entity: None,
        },
        AttrValue::Url(u) => PillInfo {
            kind: PillKind::Link,
            // A link's caption is user-authored; fall back to the URL itself.
            label: attr.label.clone().unwrap_or_else(|| u.clone()),
            dangling: false,
            trashed: false,
            url: Some(u.clone()),
            entity: None,
        },
        AttrValue::Text(t) => PillInfo {
            kind: PillKind::Document,
            label: attr.label.clone().unwrap_or_else(|| t.clone()),
            dangling: false,
            trashed: false,
            url: None,
            entity: None,
        },
        // The temporal shapes (ADR-183). Nothing inserts a pill carrying one
        // yet — the attribute chip is where these are drawn — so a stray one
        // renders as a labelled date pill.
        //
        // A floating value's day needs no zone, so it is read directly. A
        // **zoned** one is shown in the machine's zone, which is a *display*
        // choice this layer is entitled to make and the value's own zone is
        // untouched by it.
        AttrValue::FloatingDateTime(wall) => PillInfo {
            kind: PillKind::Date,
            label: attr
                .label
                .clone()
                .unwrap_or_else(|| date_label(wall.date().date())),
            dangling: false,
            trashed: false,
            url: None,
            entity: None,
        },
        AttrValue::ZonedDateTime(zoned) => PillInfo {
            kind: PillKind::Date,
            label: attr.label.clone().unwrap_or_else(|| {
                date_label(
                    crate::utils::zone::SystemZone::detect()
                        .display_date(zoned)
                        .date(),
                )
            }),
            dangling: false,
            trashed: false,
            url: None,
            entity: None,
        },
        AttrValue::Number(n) => PillInfo {
            kind: PillKind::Document,
            label: attr.label.clone().unwrap_or_else(|| n.to_string()),
            dangling: false,
            trashed: false,
            url: None,
            entity: None,
        },
        AttrValue::Bool(b) => PillInfo {
            kind: PillKind::Document,
            label: attr.label.clone().unwrap_or_else(|| b.to_string()),
            dangling: false,
            trashed: false,
            url: None,
            entity: None,
        },
        AttrValue::Document(reference) => PillInfo {
            kind: PillKind::Document,
            label: attr.label.clone().unwrap_or_else(|| "unavailable".into()),
            // A document outside the active LoroDoc cannot be inspected here;
            // location and lifecycle are supplied by Store-backed metadata.
            dangling: false,
            trashed: false,
            url: None,
            // **Both ids when there are two.** The key identifies the caption:
            // `Paragraph::adopt` carries a resolved caption forward only when
            // the key matches, so two links into two headings of one document
            // must not share one, or a rebuild smears one caption onto the
            // other. A separator that neither uuid can contain keeps it
            // unambiguous, and the document half stays parseable back out.
            entity: Some(entity_key(
                &reference.document.to_storage(),
                reference.node.map(|node| node.to_storage()).as_deref(),
            )),
        },
        AttrValue::Ref(r) => {
            // Attachments are workspace files, not nodes of this LoroDoc. Both
            // stored dialects (Document and DocumentAt) resolve through the
            // host's entity caption map — never through `ws.resolve`.
            if attr.role == "attachment" {
                let document = match r.home {
                    Some(DocRef::Document(document)) => Some(document),
                    Some(DocRef::DocumentAt { document, .. }) => Some(document),
                    _ => None,
                };
                return PillInfo {
                    kind: PillKind::File,
                    label: attr.label.clone().unwrap_or_else(|| "unavailable".into()),
                    // The host marks dangling when the file is not live and not
                    // in trash; until then a stored caption is not a break.
                    dangling: document.is_none(),
                    trashed: false,
                    url: None,
                    entity: document.map(|document| document.to_storage()),
                };
            }
            let resolved = ws.resolve(*r);
            let routed_document = matches!(r.home, Some(DocRef::DocumentAt { .. }));
            let kind = match &resolved {
                ResolvedRef::Found { id, .. } => match ws.read(*id).map(|n| n.kind) {
                    Ok(Kind::Contact) => PillKind::Contact,
                    _ => PillKind::Document,
                },
                // Nothing to inspect, so fall back on what the role implies.
                ResolvedRef::Dangling { .. } => {
                    if attr.role == "assignee" {
                        PillKind::Contact
                    } else {
                        PillKind::Document
                    }
                }
            };
            PillInfo {
                kind,
                label: attr
                    .label
                    .clone()
                    .unwrap_or_else(|| resolved.label().to_string()),
                // A routed document is outside the one LoroDoc this renderer
                // can inspect. Its stored caption is a valid manifest/search
                // label, not evidence that the link is broken.
                dangling: resolved.is_dangling() && !routed_document,
                trashed: false,
                url: None,
                entity: match r.home {
                    Some(DocRef::DocumentAt { document, .. }) => Some(document.to_storage()),
                    _ => None,
                },
            }
        }
    }
}

/// **Draw the document pills that name a folder as folders**, in the color
/// the host gave each, and turn back any that no longer do. `true` when a
/// pill changed.
///
/// A reference does not say what kind of document it names — a page and a
/// folder are saved alike — so [`info_for`] reads every one as a page and
/// this corrects it from what the host knows of the workspace.
pub fn mark_folders<'a>(
    pills: impl IntoIterator<Item = (&'a AttrId, &'a mut PillInfo)>,
    folders: &std::collections::HashMap<String, koru_draw::pill::FolderTint>,
) -> bool {
    let mut changed = false;
    for (_, info) in pills {
        if !matches!(info.kind, PillKind::Document | PillKind::Folder(_)) {
            continue;
        }
        let Some(key) = info.entity.as_deref() else {
            continue;
        };
        // A folder kept on disk is a folder whatever the host knows; what
        // the host says is whether this device can reach it, and its color.
        if is_directory_key(key) {
            let tint = folders.get(key).copied();
            let kind = PillKind::Folder(tint.unwrap_or_default());
            if info.kind != kind || info.dangling != tint.is_none() {
                info.kind = kind;
                info.dangling = tint.is_none();
                changed = true;
            }
            continue;
        }
        // A link into a heading of a page keeps its page mark; a folder has
        // no headings, so only a bare document key can name one.
        let kind = match folders.get(key) {
            Some(tint) => PillKind::Folder(*tint),
            None => PillKind::Document,
        };
        if info.kind != kind {
            info.kind = kind;
            changed = true;
        }
    }
    changed
}

/// Resolve every attribute on a node, keyed by id so a run's `pill` marker can
/// find it.
pub fn info_for_node(
    ws: &WorkspaceDoc,
    node: &koru_core::Node,
) -> std::collections::HashMap<AttrId, PillInfo> {
    node.content
        .attrs()
        .iter()
        .map(|attr| (attr.id, info_for(ws, attr)))
        .collect()
}

#[cfg(test)]
mod object_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder kept on disk reads as a folder by its role alone, and as
    /// out of reach until a host says otherwise: its record is an id, so a
    /// build or a device that knows nothing of it still shows the name.
    #[test]
    fn a_disk_folder_reads_as_a_folder_that_nobody_has_vouched_for() {
        use koru_core::attributes::ROLE_DIRECTORY_FOLDER;
        use koru_draw::pill::FolderTint;
        let ws = WorkspaceDoc::create(koru_core::WorkspaceId::new(), "t").unwrap();
        let attr = Attr::labelled(
            ROLE_DIRECTORY_FOLDER,
            AttrValue::Text("an-id".into()),
            "Reports",
        );
        let mut info = info_for(&ws, &attr);
        assert_eq!(info.kind, PillKind::Folder(FolderTint::PLAIN));
        assert_eq!(info.label, "Reports");
        assert!(info.dangling);
        assert_eq!(info.entity.as_deref(), Some("directory:an-id"));
        assert_eq!(
            info.entity.as_deref(),
            Some(directory_entity_key("an-id").as_str())
        );

        let id = attr.id;
        let blue = FolderTint::of(Some("blue"));
        let known = std::collections::HashMap::from([(directory_entity_key("an-id"), blue)]);
        assert!(mark_folders([(&id, &mut info)], &known));
        assert_eq!(info.kind, PillKind::Folder(blue));
        assert!(!info.dangling);
        assert!(!mark_folders([(&id, &mut info)], &known), "nothing new");
        // Another folder's answer is not this one's.
        let other = std::collections::HashMap::from([(directory_entity_key("other"), blue)]);
        assert!(mark_folders([(&id, &mut info)], &other));
        assert_eq!(info.kind, PillKind::Folder(FolderTint::PLAIN));
        assert!(info.dangling);

        // A record with no name and no id is still a pill, never a panic.
        let bare = Attr::new(ROLE_DIRECTORY_FOLDER, AttrValue::Text(String::new()));
        let bare = info_for(&ws, &bare);
        assert_eq!(bare.label, "Folder");
        assert_eq!(bare.entity, None);
    }
    use chrono::NaiveDate;
    use koru_core::node::{Content, Node};
    use koru_core::schema::Parent;
    use koru_core::{DocRef, DocumentId, ProfileId, Ref, WorkspaceId};

    fn ws() -> WorkspaceDoc {
        WorkspaceDoc::create(WorkspaceId::new(), "t").unwrap()
    }

    /// A quote in the chat's composer (koru-ai D88) is its own kind, captioned
    /// by the passage's start on one line in quotation marks; the passage is
    /// never the caption a `Text` record would otherwise get.
    #[test]
    fn a_quote_is_its_own_kind_captioned_by_its_start() {
        let attr = Attr::new(
            koru_core::attributes::ROLE_QUOTE,
            AttrValue::Text("g work, so \"workspaces\"\nstay together in one store".into()),
        );
        let info = info_for(&ws(), &attr);
        assert_eq!(info.kind, PillKind::Quote);
        assert_eq!(info.label, "\"g work, so \"workspaces\"\u{2026}\"");
        assert_eq!(quote_label("short"), "\"short\"");
    }

    /// A skill in the chat's composer (koru-ai D121) is its own kind,
    /// captioned by the name its agent shows, else `$name` — never read as
    /// a document's caption.
    #[test]
    fn a_skill_is_its_own_kind_captioned_by_its_name() {
        let labelled = Attr::labelled(
            koru_core::attributes::ROLE_SKILL,
            AttrValue::Text("release-notes".into()),
            "Release Notes".to_owned(),
        );
        let info = info_for(&ws(), &labelled);
        assert_eq!(info.kind, PillKind::Skill);
        assert_eq!(info.label, "Release Notes");
        let bare = Attr::new(
            koru_core::attributes::ROLE_SKILL,
            AttrValue::Text("review-pr".into()),
        );
        assert_eq!(info_for(&ws(), &bare).label, "$review-pr");
    }

    #[test]
    fn a_command_uses_the_skill_pill_and_falls_back_to_slash_name() {
        let labelled = Attr::labelled(
            koru_core::attributes::ROLE_COMMAND,
            AttrValue::Text("draft-technical".into()),
            "draft-technical".to_owned(),
        );
        let info = info_for(&ws(), &labelled);
        assert_eq!(info.kind, PillKind::Skill);
        assert_eq!(info.label, "draft-technical");
        let bare = Attr::new(
            koru_core::attributes::ROLE_COMMAND,
            AttrValue::Text("draft-technical".into()),
        );
        let bare_info = info_for(&ws(), &bare);
        assert_eq!(bare_info.kind, PillKind::Skill);
        assert_eq!(bare_info.label, "/draft-technical");
    }

    /// A Bot mentioned in the chat's composer is its own kind, captioned
    /// `@` and its name — and never by the id its record holds.
    #[test]
    fn bot_mention_chip_is_its_own_kind_and_never_shows_the_id() {
        let id = "0b8f6f0e-3c5e-4d0a-9a51-7d5b7c1f2a11";
        let labelled = Attr::labelled(
            koru_core::attributes::ROLE_BOT,
            AttrValue::Text(id.into()),
            "CFO".to_owned(),
        );
        let info = info_for(&ws(), &labelled);
        assert_eq!(info.kind, PillKind::Bot(0));
        assert_eq!(info.label, "@CFO");
        assert_eq!(info.entity.as_deref(), Some(id));
        let bare = Attr::new(koru_core::attributes::ROLE_BOT, AttrValue::Text(id.into()));
        let info = info_for(&ws(), &bare);
        assert_eq!(info.label, "@bot");
        assert!(!info.label.contains(id));
    }

    /// **Each object is its own kind under its own key** (ADR-000-objectlinks):
    /// a chat, a project and a terminal draw as the object pill with their
    /// glyph and a namespaced key; a Bot keeps the Bot chip and its bare id,
    /// which the chat composer parses.
    #[test]
    fn each_object_role_has_its_kind_and_its_key() {
        let id = "0b8f6f0e-3c5e-4d0a-9a51-7d5b7c1f2a11";
        for (kind, glyph, key) in [
            (ObjectKind::Chat, ObjectGlyph::Chat, format!("chat:{id}")),
            (
                ObjectKind::Project,
                ObjectGlyph::Project,
                format!("project:{id}"),
            ),
            (
                ObjectKind::Session,
                ObjectGlyph::Terminal,
                format!("session:{id}"),
            ),
        ] {
            let attr = koru_core::attributes::object(kind, id, "Pricing objections", "x");
            let info = info_for(&ws(), &attr);
            assert_eq!(info.kind, PillKind::Object(glyph), "{kind:?}");
            assert_eq!(info.label, "Pricing objections");
            assert_eq!(info.entity.as_deref(), Some(key.as_str()));
            assert_eq!(object_entity_key(kind, id), key);
            assert_eq!(object_kind_of(&info), Some(kind));
            assert!(!info.dangling, "not heard yet is not broken");
            assert!(!info.label.contains(id));
        }
        let bot =
            koru_core::attributes::bot_object(uuid::Uuid::parse_str(id).unwrap(), "CFO", "Bot");
        let info = info_for(&ws(), &bot);
        assert_eq!(info.kind, PillKind::Bot(0));
        assert_eq!(info.label, "@CFO", "the one place the @ is added");
        assert_eq!(
            info.entity.as_deref(),
            Some(id),
            "the bare id the composer parses"
        );
        assert_eq!(object_entity_key(ObjectKind::Bot, id), id);
        assert_eq!(object_kind_of(&info), Some(ObjectKind::Bot));
    }

    /// A record of an object's role that somehow carries no label still says
    /// what it is, and one with no id is an ordinary text pill, not a link to
    /// nothing.
    #[test]
    fn an_object_without_a_label_says_its_kind_and_one_without_an_id_is_text() {
        let id = "0b8f6f0e-3c5e-4d0a-9a51-7d5b7c1f2a11";
        let bare = Attr::new(koru_core::attributes::ROLE_CHAT, AttrValue::Text(id.into()));
        let info = info_for(&ws(), &bare);
        assert_eq!(info.kind, PillKind::Object(ObjectGlyph::Chat));
        assert_eq!(info.label, object_kind_word(ObjectKind::Chat));
        let empty = Attr::labelled(
            koru_core::attributes::ROLE_PROJECT,
            AttrValue::Text("  ".into()),
            "Website",
        );
        let info = info_for(&ws(), &empty);
        assert_eq!(info.kind, PillKind::Document);
        assert_eq!(info.entity, None);
    }

    /// The name a screen reader hears is the kind and the name, and a Bot's
    /// drops the `@` its chip draws.
    #[test]
    fn an_object_is_spoken_as_its_kind_and_its_name() {
        assert_eq!(
            object_spoken_name(ObjectKind::Chat, "Pricing objections"),
            "Chat, Pricing objections"
        );
        assert_eq!(
            object_spoken_name(ObjectKind::Project, "Website"),
            "Project, Website"
        );
        assert_eq!(
            object_spoken_name(ObjectKind::Session, "build"),
            "Terminal, build"
        );
        assert_eq!(object_spoken_name(ObjectKind::Bot, "@CFO"), "Bot, CFO");
    }

    /// The key is what `Paragraph::adopt` matches on and what a caption cache
    /// is looked up by, so a deep link has to key on both ids or two links into
    /// one document become interchangeable.
    #[test]
    fn a_document_reference_with_a_node_keys_on_both_ids() {
        let document = DocumentId::new();
        let node = koru_core::NodeId::new();
        let attr = Attr::labelled(
            "document",
            AttrValue::Document(koru_core::DocumentReference::at(document, node)),
            "Spec#Rollout".to_owned(),
        );

        let info = info_for(&ws(), &attr);

        assert_eq!(
            info.entity.as_deref(),
            Some(format!("{}#{}", document.to_storage(), node.to_storage()).as_str())
        );
        assert_eq!(
            document_of(info.entity.as_deref().unwrap()),
            document.to_storage()
        );
    }

    /// Every pill written before this keys on the document alone, and must go
    /// on doing so — the cache that feeds them is keyed that way.
    #[test]
    fn a_document_reference_without_a_node_keys_on_the_document_alone() {
        let document = DocumentId::new();
        let attr = Attr::labelled(
            "document",
            AttrValue::Document(koru_core::DocumentReference::new(document)),
            "Spec".to_owned(),
        );

        let info = info_for(&ws(), &attr);

        assert_eq!(info.entity.as_deref(), Some(document.to_storage().as_str()));
    }

    #[test]
    fn a_date_renders_itself() {
        let attr = Attr::new(
            "due",
            AttrValue::Date(koru_core::time::DateOnly::new(
                NaiveDate::from_ymd_opt(2026, 8, 2).unwrap(),
            )),
        );
        let info = info_for(&ws(), &attr);
        assert_eq!(info.kind, PillKind::Date);
        assert_eq!(info.label, "Aug 2");
    }

    #[test]
    fn a_reference_borrows_its_targets_name_and_kind() {
        let mut ws = ws();
        let kim = ws
            .insert(
                Parent::Root,
                Node::new(Kind::Contact, Content::text("Kim")).unwrap(),
            )
            .unwrap();

        let info = info_for(&ws, &Attr::new("assignee", AttrValue::Ref(Ref::new(kim))));
        assert_eq!(info.kind, PillKind::Contact);
        assert_eq!(info.label, "Kim");
        assert!(!info.dangling);
    }

    #[test]
    fn a_missing_target_still_draws() {
        let info = info_for(
            &ws(),
            &Attr::new(
                "assignee",
                AttrValue::Ref(Ref::new(koru_core::NodeId::new())),
            ),
        );
        assert!(info.dangling);
        assert_eq!(info.label, "unavailable");
        assert_eq!(
            info.kind,
            PillKind::Contact,
            "the role still tells us what it was"
        );
    }

    #[test]
    fn a_routed_document_uses_its_manifest_caption_without_looking_dangling() {
        let (profile, workspace, document) =
            (ProfileId::new(), WorkspaceId::new(), DocumentId::new());
        let attr = Attr::labelled(
            "document",
            AttrValue::Ref(Ref::in_doc(
                koru_core::NodeId::from_uuid(document.as_uuid()),
                DocRef::DocumentAt {
                    profile,
                    workspace,
                    document,
                },
            )),
            "Hello",
        );
        let info = info_for(&ws(), &attr);
        assert_eq!(info.label, "Hello");
        assert!(!info.dangling);
        assert_eq!(info.entity, Some(document.to_storage()));
    }

    /// A link's caption is content, so it survives instead of showing the URL.
    #[test]
    fn a_link_prefers_its_caption() {
        let attr = Attr::labelled(
            "link",
            AttrValue::Url("https://example.com/terms".into()),
            "Terms page",
        );
        let info = info_for(&ws(), &attr);
        assert_eq!(info.kind, PillKind::Link);
        assert_eq!(info.label, "Terms page");

        let bare = Attr::new("link", AttrValue::Url("https://example.com".into()));
        assert_eq!(info_for(&ws(), &bare).label, "https://example.com");
    }

    #[test]
    fn an_attachment_uses_either_document_dialect_and_keys_the_entity() {
        let document = DocumentId::new();
        let via_document = Attr::labelled(
            "attachment",
            AttrValue::Ref(Ref::in_doc(
                koru_core::NodeId::from_uuid(document.as_uuid()),
                DocRef::Document(document),
            )),
            "notes.pdf",
        );
        let via_at = Attr::labelled(
            "attachment",
            AttrValue::Ref(Ref::in_doc(
                koru_core::NodeId::from_uuid(document.as_uuid()),
                DocRef::DocumentAt {
                    profile: ProfileId::new(),
                    workspace: WorkspaceId::new(),
                    document,
                },
            )),
            "notes.pdf",
        );
        for attr in [via_document, via_at] {
            let info = info_for(&ws(), &attr);
            assert_eq!(info.kind, PillKind::File);
            assert_eq!(info.label, "notes.pdf");
            assert!(!info.dangling);
            assert_eq!(info.entity.as_deref(), Some(document.to_storage().as_str()));
        }
    }

    /// **A run pill is a run pill under either reader.**
    ///
    /// This build normalizes `koru.run` to `AttrValue::Document`; a build whose
    /// reader does not hands the identical record back as a `Ref` homed at the
    /// run. Both draw the same pill naming the same run, so a document written
    /// or last read by either build looks the same here.
    #[test]
    fn a_run_pill_resolves_under_either_reading_of_the_same_record() {
        let run = DocumentId::new();
        let typed = Attr::labelled(
            koru_core::attributes::ROLE_RUN,
            AttrValue::Document(koru_core::DocumentReference::new(run)),
            "Delegated run",
        );
        let homed = Attr::labelled(
            koru_core::attributes::ROLE_RUN,
            AttrValue::Ref(Ref::in_doc(
                koru_core::NodeId::from_uuid(run.as_uuid()),
                DocRef::Document(run),
            )),
            "Delegated run",
        );
        for attr in [typed, homed] {
            let info = info_for(&ws(), &attr);
            assert_eq!(info.kind, PillKind::Run);
            assert_eq!(info.label, "Delegated run");
            assert_eq!(info.entity.as_deref(), Some(run.to_storage().as_str()));
            assert_eq!(info.url, None);
        }
    }

    /// **A run this device cannot resolve is not a broken pill.** It may be
    /// executing on a machine this one has not heard from; it draws the label
    /// the delegating gesture stored, which is also exactly what an older
    /// build draws.
    #[test]
    fn an_unresolved_run_draws_its_label_and_not_a_break() {
        let info = info_for(
            &ws(),
            &Attr::labelled(
                koru_core::attributes::ROLE_RUN,
                AttrValue::Document(koru_core::DocumentReference::new(DocumentId::new())),
                "Delegated run",
            ),
        );
        assert!(!info.dangling, "an unresolved run is an ordinary state");
        assert!(!info.trashed);
        assert_eq!(info.label, "Delegated run");
    }

    /// A record with no label still says something rather than drawing an
    /// empty box. The writer always sets one; this is the belt to its braces.
    #[test]
    fn a_run_pill_without_a_label_still_has_a_caption() {
        let info = info_for(
            &ws(),
            &Attr::new(
                koru_core::attributes::ROLE_RUN,
                AttrValue::Document(koru_core::DocumentReference::new(DocumentId::new())),
            ),
        );
        assert!(!info.label.trim().is_empty());
    }

    #[test]
    fn a_schedule_pill_has_its_own_kind_and_namespaced_live_key() {
        let schedule = "00000000-0000-0000-0000-000000000123";
        let info = info_for(
            &ws(),
            &Attr::labelled(
                koru_core::attributes::ROLE_SCHEDULE,
                AttrValue::Text(schedule.into()),
                "Daily research",
            ),
        );
        assert_eq!(info.kind, PillKind::Schedule);
        assert_eq!(info.label, "Daily research");
        assert_eq!(
            info.entity.as_deref(),
            Some("schedule:00000000-0000-0000-0000-000000000123")
        );
        assert!(!info.dangling);
        let unlabeled = info_for(
            &ws(),
            &Attr::new(
                koru_core::attributes::ROLE_SCHEDULE,
                AttrValue::Text(schedule.into()),
            ),
        );
        assert_eq!(unlabeled.label, "Routine");
        assert_eq!(unlabeled.entity, info.entity);
        assert_eq!(unlabeled.kind, info.kind);
    }

    /// **Nothing on the drawing path can block.** A structural assertion, the
    /// same shape the delegation surface's own suite uses: resolving what a
    /// pill *is* reads the document in memory and nothing else, so a run's
    /// status can only ever reach a frame through a cache somebody else filled.
    #[test]
    fn resolving_a_pill_names_nothing_that_could_block() {
        let production = include_str!("pillinfo.rs")
            .split("#[cfg(test)]")
            .next()
            .expect("the module's production half");
        for forbidden in ["koru_api_client", "std::fs", "std::thread", "reqwest"] {
            assert!(
                !production.contains(forbidden),
                "pillinfo.rs names `{forbidden}`; drawing must reach nothing"
            );
        }
    }

    /// Kind follows the value, so a new role needs no change here.
    #[test]
    fn an_unknown_role_still_resolves() {
        let mut ws = ws();
        let person = ws
            .insert(
                Parent::Root,
                Node::new(Kind::Contact, Content::text("Ada")).unwrap(),
            )
            .unwrap();
        let info = info_for(
            &ws,
            &Attr::new("reviewer", AttrValue::Ref(Ref::new(person))),
        );
        assert_eq!(info.kind, PillKind::Contact);
        assert_eq!(info.label, "Ada");
    }
}
