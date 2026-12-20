// SPDX-License-Identifier: MPL-2.0

use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;
use std::path::{Path, PathBuf};

use koru_core::ids::{DocRef, DocumentReference, Ref};
use koru_core::node::{Attr, AttrValue, BlobHash, Heading, Kind, ListStyle, Node};
use koru_core::schema::{Parent, WorkspaceDoc};
use koru_core::text::{Mark, Script};
use koru_core::{NodeId, WorkspaceId};
use koru_import::{ImportError, ImportWarning, ImportWarningCode, ImportedDocument};
use koru_store_core::ids::DocumentId as StoreDocumentId;
use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

use crate::GuidIndex;
use crate::enex::{NoExternalEntityFetcher, XmlSecurityError, validate_note_xml};
use crate::resources::SpoolSet;

mod clip;

const MAX_ENML_DEPTH: usize = 128;
const ENCRYPTED_PLACEHOLDER: &str = "Imported encrypted content";
/// Left where a picture was that the note only pointed at, somewhere the
/// importer cannot follow: a file on the computer it was written on, or an
/// address with nothing in front of it.
const PICTURE_ELSEWHERE: &str = "[Picture not imported: it was not stored in the note]";
/// Left where a picture was whose data in the note could not be read.
const PICTURE_UNREADABLE: &str = "[Picture not imported: its data could not be read]";
/// A picture's address is kept as a link only up to this length; a longer one
/// is not an address anybody follows.
const MAX_PICTURE_ADDRESS: usize = 2048;
/// What a clipped page is stored as.
const CLIP_MIME: &str = "text/html";

#[derive(Clone, Copy)]
pub(crate) struct LinkContext<'a> {
    pub file_index: usize,
    pub guids: &'a GuidIndex,
}

pub(crate) struct ConvertedNote {
    pub snapshot: Vec<u8>,
    pub warnings: Vec<ImportWarning>,
    pub files: Vec<ImportedDocument>,
    pub bindings: Vec<PendingResourceBinding>,
    pub inline_pictures: Vec<InlinePicture>,
}

/// A picture a note carries inside its own markup (`<img src="data:...">`)
/// instead of as an attached resource. The note was read whole, so its bytes
/// are here; the caller spools them beside the attached resources and binds
/// `node` to that spool, and from there it is stored like any other picture.
/// `document` is the document `node` is in: the note for a picture, or the
/// file made for a drawing that is kept as an attachment.
pub(crate) struct InlinePicture {
    pub document: StoreDocumentId,
    pub node: NodeId,
    pub mime: &'static str,
    pub filename: String,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Debug)]
pub(crate) struct NoteResource {
    pub ordinal: usize,
    pub md5: Option<String>,
    pub spool: Option<usize>,
    pub mime: String,
    pub filename: Option<String>,
    pub attachment: bool,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

pub(crate) struct PendingResourceBinding {
    pub document: StoreDocumentId,
    pub node: NodeId,
    pub spool: usize,
    pub mime: String,
    pub filename: Option<String>,
}

/// Why one note could not be converted.
///
/// **Every one of these leaves out that note and nothing else.** A note is
/// parsed on its own, from its own text, so nothing a note holds can reach
/// another note or the envelope around them. Two of these used to cost far
/// more than the note: an unsafe one refused the whole export, and one the
/// document model refused ended the import. One note in thirty thousand then
/// decided whether the other thirty thousand arrived.
#[derive(Debug)]
pub(crate) enum EnmlError {
    /// The note breaks an XML safety rule or limit; the text says which.
    Unsafe(String),
    /// The note's markup is not well formed.
    Malformed(String),
    /// The document model refused something the note produced.
    Build(ImportError),
}

impl EnmlError {
    /// The reason, for the log and the warning. It names a rule or repeats a
    /// parser message; it never quotes the note.
    pub(crate) fn reason(&self) -> String {
        match self {
            Self::Unsafe(reason) => format!("unsafe markup: {reason}"),
            Self::Malformed(reason) => format!("malformed markup: {reason}"),
            Self::Build(error) => format!("could not be built: {error}"),
        }
    }
}

#[derive(Clone, Debug)]
enum EnmlNode {
    Element(EnmlElement),
    Text(String),
}

#[derive(Clone, Debug)]
struct EnmlElement {
    name: String,
    attributes: Vec<(String, String)>,
    children: Vec<EnmlNode>,
}

impl EnmlElement {
    fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find_map(|(key, value)| key.eq_ignore_ascii_case(name).then_some(value.as_str()))
    }

    fn hidden(&self) -> bool {
        self.style_value("display")
            .and_then(|value| value.split('!').next())
            .map(str::trim)
            .is_some_and(|value| value.eq_ignore_ascii_case("none"))
    }

    fn style_value(&self, wanted: &str) -> Option<&str> {
        self.attribute("style")?.split(';').find_map(|declaration| {
            let (name, value) = declaration.split_once(':')?;
            name.trim()
                .eq_ignore_ascii_case(wanted)
                .then_some(value.trim())
        })
    }

    /// Whether an Evernote `--en-*: true` marker is set in the style.
    fn style_flag(&self, wanted: &str) -> bool {
        self.style_value(wanted)
            .is_some_and(|value| value.eq_ignore_ascii_case("true"))
    }

    fn has_element_child(&self) -> bool {
        self.children
            .iter()
            .any(|child| matches!(child, EnmlNode::Element(_)))
    }
}

#[derive(Clone, Default)]
struct InlineState {
    marks: Vec<Mark>,
    highlight: Option<String>,
    script: Option<Script>,
}

#[derive(Clone)]
struct ScriptSpan {
    start: usize,
    end: usize,
    script: Script,
}

#[derive(Clone)]
struct MarkSpan {
    start: usize,
    end: usize,
    mark: Mark,
}

#[derive(Clone)]
struct HighlightSpan {
    start: usize,
    end: usize,
    color: String,
}

#[derive(Clone)]
struct LinkSpan {
    start: usize,
    end: usize,
    target: String,
}

#[derive(Clone, Default)]
struct InlineBuffer {
    text: String,
    marks: Vec<MarkSpan>,
    highlights: Vec<HighlightSpan>,
    scripts: Vec<ScriptSpan>,
    links: Vec<LinkSpan>,
}

impl InlineBuffer {
    fn append(&mut self, text: &str, state: &InlineState) {
        let start = self.text.len();
        let at_edge =
            self.text.is_empty() || self.text.ends_with(|last: char| last.is_ascii_whitespace());
        self.text.push_str(&fold_line_breaks(text, at_edge));
        let end = self.text.len();
        if start == end {
            return;
        }
        self.marks.extend(
            state
                .marks
                .iter()
                .copied()
                .map(|mark| MarkSpan { start, end, mark }),
        );
        if let Some(color) = &state.highlight {
            self.highlights.push(HighlightSpan {
                start,
                end,
                color: color.clone(),
            });
        }
        if let Some(script) = state.script {
            self.scripts.push(ScriptSpan { start, end, script });
        }
    }
}

/// The links to place in one text, last first, none inside another.
///
/// **A link inside a link is dropped, and the outer one kept.** A picture
/// that is a web address leaves its address as a link, and a web clip very
/// often wraps that picture in a link of its own, so the two spans overlap.
/// Each link replaces its text with one pill, which moves everything after
/// it: placing the inner one first left the outer span pointing past the end
/// of the text, and the whole note failed to build. The outer link is what a
/// click did in the source, and its label still shows the picture's address.
///
/// A span that is empty, runs past the text or does not fall on character
/// boundaries is dropped as well: a link is not worth a note.
fn outermost_links(mut links: Vec<LinkSpan>, text: &str) -> Vec<LinkSpan> {
    links.retain(|link| {
        link.start < link.end
            && link.end <= text.len()
            && text.is_char_boundary(link.start)
            && text.is_char_boundary(link.end)
    });
    links.sort_by(|a, b| a.start.cmp(&b.start).then(b.end.cmp(&a.end)));
    let mut kept: Vec<LinkSpan> = Vec::with_capacity(links.len());
    for link in links {
        if kept.last().is_none_or(|last| link.start >= last.end) {
            kept.push(link);
        }
    }
    kept.reverse();
    kept
}

/// Text with every line break folded into the space it stands for.
///
/// **A line break in note markup is whitespace, never a new line.** The format
/// is HTML's: a new line is a `<br>` or a new block, and a newline inside a
/// run of text is how the source happened to be wrapped. Koru's rows hold one
/// line each and refuse a newline outright, so text copied through as it was
/// written made the document model reject the note, and that one note ended
/// the import of the whole export it came from.
///
/// A run of whitespace that contains a line break becomes one space. It
/// becomes nothing where a space would only repeat one: at the start of a row
/// or after whitespace already there, which is what `at_edge` says of the text
/// this continues. Spaces and tabs with no line break in them are left exactly
/// as they were.
pub(crate) fn fold_line_breaks(text: &str, at_edge: bool) -> std::borrow::Cow<'_, str> {
    if !text.contains(['\n', '\r']) {
        return std::borrow::Cow::Borrowed(text);
    }
    let mut folded = String::with_capacity(text.len());
    let mut rest = text;
    while !rest.is_empty() {
        let run_len = rest
            .find(|character: char| !character.is_ascii_whitespace())
            .unwrap_or(rest.len());
        let (run, tail) = rest.split_at(run_len);
        if !run.contains(['\n', '\r']) {
            folded.push_str(run);
        } else if !(folded.is_empty() && at_edge) {
            folded.push(' ');
        }
        let word_len = tail
            .find(|character: char| character.is_ascii_whitespace())
            .unwrap_or(tail.len());
        folded.push_str(&tail[..word_len]);
        rest = &tail[word_len..];
    }
    std::borrow::Cow::Owned(folded)
}

#[cfg(test)]
pub(crate) fn convert_note(
    workspace: WorkspaceId,
    title: &str,
    enml: &str,
    source: &Path,
) -> Result<ConvertedNote, EnmlError> {
    convert_note_with_resources(
        workspace,
        StoreDocumentId::new(),
        0,
        title,
        enml,
        source,
        &[],
        None,
        None,
    )
}

pub(crate) fn convert_note_with_resources(
    workspace: WorkspaceId,
    document_id: StoreDocumentId,
    note_ordinal: usize,
    title: &str,
    enml: &str,
    source: &Path,
    resources: &[NoteResource],
    spools: Option<&SpoolSet>,
    links: Option<LinkContext<'_>>,
) -> Result<ConvertedNote, EnmlError> {
    let root = parse_enml(enml)?;
    if root.name != "en-note" {
        return Err(EnmlError::Malformed(
            "Evernote note content has no en-note root".into(),
        ));
    }

    let mut document = WorkspaceDoc::create(workspace, title).map_err(build_error)?;
    let title_row = document
        .insert(Parent::Root, Node::document(title).map_err(build_error)?)
        .map_err(build_error)?;
    let mut converter = Converter {
        document,
        source: source.to_path_buf(),
        warnings: Vec::new(),
        workspace,
        document_id,
        note_ordinal,
        title,
        resources,
        spools,
        clips: 0,
        used_resources: BTreeSet::new(),
        files: Vec::new(),
        file_by_resource: BTreeMap::new(),
        bindings: Vec::new(),
        inline_pictures: Vec::new(),
        links,
    };
    if contains_modern_task_payload(&root) {
        converter.warn_once(
            ImportWarningCode::EvernoteTaskPayloadUnsupported,
            "Evernote task payload was preserved without task semantics",
        );
    }
    if clip::is_clip(&root) {
        converter.render_clip(&root, title_row)?;
    } else if !root.hidden() {
        converter.render_flow(&root.children, title_row, false)?;
    }
    converter.render_unreferenced(title_row)?;
    let snapshot = converter.document.export_snapshot().map_err(build_error)?;
    Ok(ConvertedNote {
        snapshot,
        warnings: converter.warnings,
        files: converter.files,
        bindings: converter.bindings,
        inline_pictures: converter.inline_pictures,
    })
}

fn build_error(error: impl std::fmt::Display) -> EnmlError {
    EnmlError::Build(ImportError::new(error.to_string()))
}

fn parse_enml(enml: &str) -> Result<EnmlElement, EnmlError> {
    validate_note_xml(Cursor::new(enml.as_bytes()), &NoExternalEntityFetcher).map_err(|error| {
        match error {
            XmlSecurityError::Malformed(message) => EnmlError::Malformed(message),
            unsafe_xml @ (XmlSecurityError::ForbiddenDoctype
            | XmlSecurityError::ForbiddenEntity(_)
            | XmlSecurityError::ExternalFetch(_)) => EnmlError::Unsafe(unsafe_xml.to_string()),
        }
    })?;

    let mut reader = Reader::from_str(enml);
    reader.config_mut().check_end_names = true;
    let mut stack = Vec::<EnmlElement>::new();
    let mut root = None;

    loop {
        match reader.read_event() {
            Ok(Event::Start(start)) => {
                if stack.len() >= MAX_ENML_DEPTH {
                    return Err(too_deep());
                }
                stack.push(element(&reader, &start)?);
            }
            Ok(Event::Empty(start)) => {
                if stack.len() >= MAX_ENML_DEPTH {
                    return Err(too_deep());
                }
                append_element(&mut stack, &mut root, element(&reader, &start)?)?;
            }
            Ok(Event::Text(text)) => {
                let decoded = text
                    .xml10_content()
                    .map_err(|error| EnmlError::Malformed(error.to_string()))?;
                append_text(&mut stack, decoded.into_owned())?;
            }
            Ok(Event::CData(text)) => {
                let decoded = text
                    .xml10_content()
                    .map_err(|error| EnmlError::Malformed(error.to_string()))?;
                append_text(&mut stack, decoded.into_owned())?;
            }
            Ok(Event::GeneralRef(reference)) => {
                let decoded = crate::enex::reference_text(reference.as_ref())
                    .ok_or_else(|| EnmlError::Malformed("invalid character reference".into()))?;
                append_text(&mut stack, decoded)?;
            }
            Ok(Event::End(_)) => {
                let completed = stack
                    .pop()
                    .ok_or_else(|| EnmlError::Malformed("ENML end tag without a start".into()))?;
                append_element(&mut stack, &mut root, completed)?;
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(error) => return Err(EnmlError::Malformed(error.to_string())),
        }
    }

    if !stack.is_empty() {
        return Err(EnmlError::Malformed("truncated ENML".into()));
    }
    root.ok_or_else(|| EnmlError::Malformed("empty ENML".into()))
}

fn too_deep() -> EnmlError {
    EnmlError::Unsafe(format!("markup nested deeper than {MAX_ENML_DEPTH} levels"))
}

fn element(reader: &Reader<&[u8]>, start: &BytesStart<'_>) -> Result<EnmlElement, EnmlError> {
    let name = String::from_utf8_lossy(start.local_name().as_ref()).to_ascii_lowercase();
    let mut attributes = Vec::new();
    for attribute in start.attributes() {
        let attribute = attribute.map_err(|error| EnmlError::Malformed(error.to_string()))?;
        let key = String::from_utf8_lossy(attribute.key.local_name().as_ref()).to_ascii_lowercase();
        let raw = reader
            .decoder()
            .decode(attribute.value.as_ref())
            .map_err(|error| EnmlError::Malformed(error.to_string()))?;
        let value = attribute_text(&raw)
            .ok_or_else(|| EnmlError::Malformed("invalid reference in an attribute".into()))?;
        attributes.push((key, value));
    }
    Ok(EnmlElement {
        name,
        attributes,
        children: Vec::new(),
    })
}

/// An attribute's value with its references replaced by what they stand for.
///
/// The XML reader's own decoder knows only the five built-in names, so a
/// `title="a&nbsp;b"` made it refuse the element. This uses the same table the
/// text of a note does. Line breaks and tabs become spaces, as XML says an
/// attribute's value reads.
fn attribute_text(raw: &str) -> Option<String> {
    let mut text = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(start) = rest.find('&') {
        push_attribute_run(&mut text, &rest[..start]);
        let after = &rest[start + 1..];
        let end = after.find(';')?;
        text.push_str(&crate::enex::reference_text(after[..end].as_bytes())?);
        rest = &after[end + 1..];
    }
    push_attribute_run(&mut text, rest);
    Some(text)
}

fn push_attribute_run(text: &mut String, run: &str) {
    text.extend(run.chars().map(|character| match character {
        '\n' | '\r' | '\t' => ' ',
        other => other,
    }));
}

fn append_element(
    stack: &mut [EnmlElement],
    root: &mut Option<EnmlElement>,
    element: EnmlElement,
) -> Result<(), EnmlError> {
    if let Some(parent) = stack.last_mut() {
        parent.children.push(EnmlNode::Element(element));
        return Ok(());
    }
    if root.replace(element).is_some() {
        return Err(EnmlError::Malformed("multiple ENML roots".into()));
    }
    Ok(())
}

fn append_text(stack: &mut [EnmlElement], text: String) -> Result<(), EnmlError> {
    let Some(parent) = stack.last_mut() else {
        if text.trim().is_empty() {
            return Ok(());
        }
        return Err(EnmlError::Malformed("text outside the ENML root".into()));
    };
    parent.children.push(EnmlNode::Text(text));
    Ok(())
}

struct Converter<'a> {
    document: WorkspaceDoc,
    source: PathBuf,
    warnings: Vec<ImportWarning>,
    workspace: WorkspaceId,
    document_id: StoreDocumentId,
    note_ordinal: usize,
    title: &'a str,
    resources: &'a [NoteResource],
    /// Where the note's resources are held, for the few that are read while
    /// the note is converted. `None` when there is nothing to read from.
    spools: Option<&'a SpoolSet>,
    /// How many clipped pages this note has been given a file for.
    clips: usize,
    used_resources: BTreeSet<usize>,
    files: Vec<ImportedDocument>,
    file_by_resource: BTreeMap<usize, (StoreDocumentId, NodeId, String)>,
    bindings: Vec<PendingResourceBinding>,
    inline_pictures: Vec<InlinePicture>,
    links: Option<LinkContext<'a>>,
}

impl Converter<'_> {
    fn render_flow(
        &mut self,
        nodes: &[EnmlNode],
        parent: NodeId,
        ensure_empty: bool,
    ) -> Result<(), EnmlError> {
        let mut inline = Vec::<EnmlNode>::new();
        let mut rendered = false;
        for node in nodes {
            if let EnmlNode::Element(element) = node
                && element.hidden()
            {
                continue;
            }
            if let EnmlNode::Element(element) = node
                && is_block(element)
            {
                rendered |= self.flush_inline(&inline, parent, Kind::Paragraph, None, false)?;
                inline.clear();
                rendered |= self.render_block(element, parent)?;
            } else {
                inline.push(node.clone());
            }
        }
        self.flush_inline(
            &inline,
            parent,
            Kind::Paragraph,
            None,
            ensure_empty && !rendered,
        )?;
        Ok(())
    }

    fn render_block(&mut self, element: &EnmlElement, parent: NodeId) -> Result<bool, EnmlError> {
        if element.hidden() {
            return Ok(false);
        }
        if clip::is_clip(element) {
            return self.render_clip(element, parent);
        }
        match element.name.as_str() {
            "table" => self.render_table(element, parent),
            "en-crypt" => {
                self.document
                    .insert(
                        Parent::Node(parent),
                        Node::paragraph(ENCRYPTED_PLACEHOLDER).map_err(build_error)?,
                    )
                    .map_err(build_error)?;
                Ok(true)
            }
            "en-media" => self.render_media(element, parent),
            "img" if is_inline_picture(element) => self.render_inline_picture(element, parent),
            "p" if element.children.iter().any(|child| {
                matches!(child, EnmlNode::Element(child)
                    if child.name == "en-media" || is_inline_picture(child))
            }) =>
            {
                self.render_flow(&element.children, parent, true)?;
                Ok(true)
            }
            "p" => self.flush_inline(&element.children, parent, Kind::Paragraph, None, true),
            "div" if element.style_flag("--en-callout") => self.render_callout(element, parent),
            "div" => {
                self.render_flow(&element.children, parent, true)?;
                Ok(true)
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let level = element.name.as_bytes()[1] - b'0';
                self.flush_inline(
                    &element.children,
                    parent,
                    Kind::Paragraph,
                    Heading::from_level(i64::from(level)),
                    true,
                )
            }
            "blockquote" => self.flush_inline(&element.children, parent, Kind::Quote, None, true),
            "pre" | "code" => {
                let mut text = String::new();
                collect_code_text(&element.children, &mut text);
                self.document
                    .insert(Parent::Node(parent), Node::code(text).map_err(build_error)?)
                    .map_err(build_error)?;
                Ok(true)
            }
            "ul" => self.render_list(element, parent, ListStyle::Bullet),
            "ol" => self.render_list(element, parent, ListStyle::Numbered),
            "hr" => {
                self.document
                    .insert(Parent::Node(parent), Node::divider().map_err(build_error)?)
                    .map_err(build_error)?;
                Ok(true)
            }
            // A list of terms and what they mean: each term is a bold line
            // and each meaning the plain line, or the blocks, under it.
            "dl" | "dd" => {
                self.render_flow(&element.children, parent, false)?;
                Ok(has_content(element))
            }
            "dt" => {
                let term = EnmlElement {
                    name: "strong".into(),
                    attributes: Vec::new(),
                    children: element.children.clone(),
                };
                self.render_flow(&[EnmlNode::Element(term)], parent, false)?;
                Ok(has_content(element))
            }
            _ if element.has_element_child() => {
                self.render_flow(&element.children, parent, false)?;
                Ok(true)
            }
            _ => {
                if textual_content(element).trim().is_empty() {
                    return Ok(false);
                }
                self.warn_unknown(&element.name);
                self.flush_inline(&element.children, parent, Kind::Paragraph, None, false)
            }
        }
    }

    /// An Evernote callout — `<div style="--en-callout:true; --en-emoji:🤖">`
    /// around its blocks — is a Koru callout box at the div's slot, carrying
    /// the emoji (absent means Evernote's 💡, which is also Koru's default),
    /// with everything inside the div — paragraphs, lists, tables, headings
    /// — rendered under it in the order it was written. A callout with
    /// nothing in it gets an empty line, as any empty flow does, so the box
    /// is never a node no row shows.
    fn render_callout(&mut self, element: &EnmlElement, parent: NodeId) -> Result<bool, EnmlError> {
        let icon = element
            .style_value("--en-emoji")
            .map(|value| value.trim_matches(['"', '\'']).trim())
            .filter(|value| !value.is_empty());
        let callout = self
            .document
            .insert(
                Parent::Node(parent),
                Node::callout(icon, None).map_err(build_error)?,
            )
            .map_err(build_error)?;
        self.render_flow(&element.children, callout, true)?;
        Ok(true)
    }

    fn render_table(&mut self, table: &EnmlElement, parent: NodeId) -> Result<bool, EnmlError> {
        let rows = table_rows(table);
        if rows.is_empty() {
            return Ok(false);
        }
        let merged = rows
            .iter()
            .flatten()
            .any(|cell| attribute_span(cell, "rowspan") > 1 || attribute_span(cell, "colspan") > 1);
        let width = rows.iter().map(Vec::len).max().unwrap_or(0);
        if width == 0 {
            return Ok(false);
        }
        let mut rendered = rows
            .iter()
            .map(|row| {
                let mut cells = row
                    .iter()
                    .map(|cell| gfm_cell_text(cell))
                    .collect::<Vec<_>>();
                cells.resize(width, String::new());
                format!("| {} |", cells.join(" | "))
            })
            .collect::<Vec<_>>();
        rendered.insert(1, format!("| {} |", vec!["---"; width].join(" | ")));
        // A table's caption is a bold line above it: Koru's tables have no
        // caption of their own, and the words say what the table is.
        for child in &table.children {
            if let EnmlNode::Element(caption) = child
                && caption.name == "caption"
                && !textual_content(caption).trim().is_empty()
            {
                let line = EnmlElement {
                    name: "strong".into(),
                    attributes: Vec::new(),
                    children: caption.children.clone(),
                };
                self.render_flow(&[EnmlNode::Element(line)], parent, false)?;
            }
        }
        self.document
            .insert(
                Parent::Node(parent),
                Node::table(rendered.join("\n")).map_err(build_error)?,
            )
            .map_err(build_error)?;
        if merged {
            self.warn_once(
                ImportWarningCode::EvernoteMergedTableCells,
                "Evernote merged table cells were rectangularized",
            );
        }
        Ok(true)
    }

    /// **A clipped web page becomes a file of its own**, an HTML page that
    /// holds its pictures, attached where the clip stood, under a link to
    /// the address it was clipped from. Nothing in the clip is turned into
    /// rows of the note: see [`clip`] for why.
    ///
    /// A picture placed in the file is not listed in the note again. Anything
    /// else the clip names (another kind of file, or a picture too large for
    /// the page) is named in the page and listed in the note as an
    /// attachment, since the page cannot hold it.
    fn render_clip(&mut self, element: &EnmlElement, parent: NodeId) -> Result<bool, EnmlError> {
        let from = clip::clipped_from(element);
        let (resources, spools, note_ordinal) = (self.resources, self.spools, self.note_ordinal);
        let mut budget = clip::PICTURE_BUDGET;
        let mut placed = Vec::new();
        let mut missing = Vec::new();
        let bytes = clip::page_with_missing(
            self.title,
            from.as_deref(),
            element,
            &mut missing,
            &mut |hash| {
                let Some(resource) = resources
                    .iter()
                    .find(|resource| resource.md5.as_deref() == Some(hash))
                else {
                    return clip::Held::Elsewhere(None);
                };
                let name = resource.filename.clone().unwrap_or_else(|| {
                    generated_filename(note_ordinal, resource.ordinal, &resource.mime)
                });
                if !resource.mime.starts_with("image/") || resource.attachment {
                    return clip::Held::Elsewhere(Some(name));
                }
                let (Some(spools), Some(spool)) = (spools, resource.spool) else {
                    return clip::Held::Elsewhere(Some(name));
                };
                match spools.read_within(spool, budget) {
                    Ok(bytes) => {
                        budget -= bytes.len() as u64;
                        placed.push(resource.ordinal);
                        clip::Held::Picture(clip::Picture {
                            mime: resource.mime.clone(),
                            bytes,
                        })
                    }
                    Err(_) => clip::Held::Elsewhere(Some(name)),
                }
            },
        );
        self.used_resources.extend(placed);
        for detail in missing {
            self.warn_missing_resource(detail);
        }

        let ordinal = self.inline_pictures.len();
        let filename = clip::filename(self.title, self.note_ordinal, self.clips);
        self.clips += 1;
        let (file_id, root_id) =
            self.push_file(&filename, inline_pending_hash(ordinal), CLIP_MIME)?;
        self.inline_pictures.push(InlinePicture {
            document: file_id,
            node: root_id,
            mime: CLIP_MIME,
            filename: filename.clone(),
            bytes,
        });
        if let Some(from) = from {
            let link = EnmlElement {
                name: "a".into(),
                attributes: vec![("href".into(), from.clone())],
                children: vec![EnmlNode::Text(from)],
            };
            self.flush_inline(
                &[EnmlNode::Element(link)],
                parent,
                Kind::Paragraph,
                None,
                false,
            )?;
        }
        self.attach_pill(parent, file_id, root_id, filename)?;
        Ok(true)
    }

    fn render_media(&mut self, element: &EnmlElement, parent: NodeId) -> Result<bool, EnmlError> {
        let Some(hash) = element
            .attribute("hash")
            .map(|hash| hash.trim().to_ascii_lowercase())
        else {
            return self.render_missing(parent, media_detail(element));
        };
        let Some(resource) = self
            .resources
            .iter()
            .find(|resource| resource.md5.as_deref() == Some(hash.as_str()))
            .cloned()
        else {
            return self.render_missing(parent, media_detail(element));
        };
        self.used_resources.insert(resource.ordinal);
        if let Some(media_type) = element.attribute("type")
            && !media_type.trim().eq_ignore_ascii_case(&resource.mime)
        {
            self.warn_resource(
                ImportWarningCode::EvernoteMimeMismatch,
                &format!(
                    "media marked {} points at a {} resource",
                    crate::resources::log_token(media_type),
                    crate::resources::log_token(&resource.mime)
                ),
            );
        }
        self.render_resource(&resource, parent)?;
        Ok(true)
    }

    /// A picture held in the note's own markup becomes an image row, the
    /// same row an attached picture makes. What the markup says the data is
    /// does not decide what is stored as a picture: only the kinds the
    /// importer recognizes from their first bytes are, and an icon file is
    /// converted to one of them. A drawing (SVG) is kept as a file at the
    /// same place, since Koru does not draw one. Anything else leaves a line
    /// saying a picture was there.
    fn render_inline_picture(
        &mut self,
        element: &EnmlElement,
        parent: NodeId,
    ) -> Result<bool, EnmlError> {
        let ordinal = self.inline_pictures.len();
        match inline_data(element.attribute("src").unwrap_or("")) {
            Ok(InlineData::Picture(mime, bytes)) => {
                let node = self
                    .document
                    .insert(
                        Parent::Node(parent),
                        Node::image(inline_pending_hash(ordinal), mime, None, None)
                            .map_err(build_error)?,
                    )
                    .map_err(build_error)?;
                let filename = self.inline_filename("picture", ordinal, mime);
                let _ = self.document.set_name(node, Some(&filename));
                self.inline_pictures.push(InlinePicture {
                    document: self.document_id,
                    node,
                    mime,
                    filename,
                    bytes,
                });
            }
            Ok(InlineData::Drawing(bytes)) => {
                let filename = self.inline_filename("drawing", ordinal, DRAWING_MIME);
                let (file_id, root_id) =
                    self.push_file(&filename, inline_pending_hash(ordinal), DRAWING_MIME)?;
                self.inline_pictures.push(InlinePicture {
                    document: file_id,
                    node: root_id,
                    mime: DRAWING_MIME,
                    filename: filename.clone(),
                    bytes,
                });
                self.attach_pill(parent, file_id, root_id, filename)?;
            }
            Err(why) => {
                self.warn_resource(
                    ImportWarningCode::EvernoteUnknownElement,
                    &format!("an inline picture was left out: {why}"),
                );
                self.document
                    .insert(
                        Parent::Node(parent),
                        Node::paragraph(PICTURE_UNREADABLE).map_err(build_error)?,
                    )
                    .map_err(build_error)?;
            }
        }
        Ok(true)
    }

    fn inline_filename(&self, stem: &str, ordinal: usize, mime: &str) -> String {
        format!(
            "{stem}-{}-{}.{}",
            self.note_ordinal + 1,
            ordinal + 1,
            extension_for_mime(mime)
        )
    }

    /// A file document of its own for an attachment, staged beside the note.
    fn push_file(
        &mut self,
        filename: &str,
        hash: BlobHash,
        mime: &str,
    ) -> Result<(StoreDocumentId, NodeId), EnmlError> {
        let file_id = StoreDocumentId::new();
        let root_id = NodeId::from_uuid(file_id.as_uuid());
        let mut file = WorkspaceDoc::create(self.workspace, filename).map_err(build_error)?;
        let mut root = Node::file(filename, hash, mime.to_owned()).map_err(build_error)?;
        root.id = root_id;
        file.insert(Parent::Root, root).map_err(build_error)?;
        self.files.push(ImportedDocument {
            id: file_id,
            source: self.source.clone(),
            title: filename.to_owned(),
            kind: koru_core::explore::KIND_FILE.to_owned(),
            mime: Some(mime.to_owned()),
            parent: None,
            trashed: false,
            trashed_at: None,
            snapshot: file.export_snapshot().map_err(build_error)?,
        });
        Ok((file_id, root_id))
    }

    /// A line in the note that holds the attachment's pill.
    fn attach_pill(
        &mut self,
        parent: NodeId,
        file_id: StoreDocumentId,
        root_id: NodeId,
        label: String,
    ) -> Result<NodeId, EnmlError> {
        let paragraph = self
            .document
            .insert(
                Parent::Node(parent),
                Node::paragraph("").map_err(build_error)?,
            )
            .map_err(build_error)?;
        let target = Ref::in_doc(
            root_id,
            DocRef::Document(koru_core::DocumentId::from_uuid(file_id.as_uuid())),
        );
        let attr = Attr::labelled("attachment", AttrValue::Ref(target), label);
        self.document
            .insert_pill(paragraph, 0, &attr)
            .map_err(build_error)?;
        Ok(paragraph)
    }

    /// What stands in the text where a picture was that the note only
    /// pointed at. A web address is kept as a link, so the picture can still
    /// be reached; the importer fetches nothing. Anything else leaves a line
    /// saying a picture was there. A picture one pixel wide or high is a
    /// spacer or a tracker, never something a reader saw, and leaves nothing.
    fn place_picture_address(
        &mut self,
        element: &EnmlElement,
        state: &InlineState,
        segments: &mut [InlineBuffer],
    ) {
        let invisible = ["width", "height"].iter().any(|side| {
            element
                .attribute(side)
                .is_some_and(|size| matches!(size.trim(), "0" | "1" | "0px" | "1px"))
        });
        if invisible {
            return;
        }
        let segment = segments
            .last_mut()
            .expect("inline collection starts with a segment");
        if !segment.text.is_empty() && !segment.text.ends_with(char::is_whitespace) {
            segment.append(" ", state);
        }
        match element.attribute("src").map(str::trim).filter(|address| {
            is_web_address(address)
                && address.len() <= MAX_PICTURE_ADDRESS
                && !address.contains(char::is_whitespace)
        }) {
            Some(address) => {
                let start = segment.text.len();
                segment.append(address, state);
                segment.links.push(LinkSpan {
                    start,
                    end: segment.text.len(),
                    target: address.to_owned(),
                });
            }
            None => segment.append(PICTURE_ELSEWHERE, state),
        }
    }

    fn render_missing(
        &mut self,
        parent: NodeId,
        detail: Option<String>,
    ) -> Result<bool, EnmlError> {
        self.document
            .insert(
                Parent::Node(parent),
                Node::paragraph(missing_placeholder(detail.as_deref())).map_err(build_error)?,
            )
            .map_err(build_error)?;
        self.warn_missing_resource(detail);
        Ok(true)
    }

    fn render_resource(
        &mut self,
        resource: &NoteResource,
        parent: NodeId,
    ) -> Result<NodeId, EnmlError> {
        let Some(spool) = resource.spool else {
            self.render_missing(parent, resource_detail(resource))?;
            return Ok(parent);
        };
        let filename = resource.filename.clone().unwrap_or_else(|| {
            generated_filename(self.note_ordinal, resource.ordinal, &resource.mime)
        });
        if resource.mime.starts_with("image/") && !resource.attachment {
            let node = self
                .document
                .insert(
                    Parent::Node(parent),
                    Node::image(
                        pending_hash(spool),
                        resource.mime.clone(),
                        resource.width,
                        resource.height,
                    )
                    .map_err(build_error)?,
                )
                .map_err(build_error)?;
            let _ = self.document.set_name(node, Some(&filename));
            self.bindings.push(PendingResourceBinding {
                document: self.document_id,
                node,
                spool,
                mime: resource.mime.clone(),
                filename: Some(filename),
            });
            return Ok(node);
        }

        let (file_id, root_id, label) =
            if let Some(existing) = self.file_by_resource.get(&resource.ordinal) {
                existing.clone()
            } else {
                let (file_id, root_id) =
                    self.push_file(&filename, pending_hash(spool), &resource.mime)?;
                self.bindings.push(PendingResourceBinding {
                    document: file_id,
                    node: root_id,
                    spool,
                    mime: resource.mime.clone(),
                    filename: Some(filename.clone()),
                });
                self.file_by_resource
                    .insert(resource.ordinal, (file_id, root_id, filename.clone()));
                (file_id, root_id, filename)
            };
        self.attach_pill(parent, file_id, root_id, label)
    }

    fn render_unreferenced(&mut self, parent: NodeId) -> Result<(), EnmlError> {
        let unreferenced = self
            .resources
            .iter()
            .filter(|resource| !self.used_resources.contains(&resource.ordinal))
            .cloned()
            .collect::<Vec<_>>();
        if unreferenced.is_empty() {
            return Ok(());
        }
        let heading = self
            .document
            .insert(
                Parent::Node(parent),
                Node::paragraph("Attachments").map_err(build_error)?,
            )
            .map_err(build_error)?;
        self.document
            .set_heading(heading, Heading::from_level(2))
            .map_err(build_error)?;
        for resource in unreferenced {
            self.used_resources.insert(resource.ordinal);
            self.render_resource(&resource, parent)?;
        }
        Ok(())
    }

    fn warn_resource(&mut self, code: ImportWarningCode, message: &str) {
        self.warnings.push(ImportWarning {
            subject: None,
            source: self.source.clone(),
            code: Some(code),
            arguments: Vec::new(),
            message: message.to_owned(),
        });
    }

    fn warn_missing_resource(&mut self, detail: Option<String>) {
        let message = match detail.as_deref() {
            Some(detail) => format!("Evernote media referenced a missing resource ({detail})"),
            None => "Evernote media referenced a missing resource".to_owned(),
        };
        self.warnings.push(ImportWarning {
            subject: None,
            source: self.source.clone(),
            code: Some(ImportWarningCode::EvernoteMissingResource),
            arguments: detail.into_iter().collect(),
            message,
        });
    }

    fn render_list(
        &mut self,
        element: &EnmlElement,
        parent: NodeId,
        style: ListStyle,
    ) -> Result<bool, EnmlError> {
        let block = self
            .document
            .insert(
                Parent::Node(parent),
                Node::list_block().map_err(build_error)?,
            )
            .map_err(build_error)?;
        self.document
            .set_list_style(block, Some(style))
            .map_err(build_error)?;

        let mut items = 0usize;
        for child in &element.children {
            let EnmlNode::Element(item) = child else {
                continue;
            };
            if item.name != "li" || item.hidden() {
                continue;
            }
            let mut inline = Vec::new();
            let mut nested = Vec::new();
            for child in &item.children {
                if let EnmlNode::Element(element) = child
                    && matches!(element.name.as_str(), "ul" | "ol")
                {
                    nested.push(element);
                } else {
                    inline.push(child.clone());
                }
            }
            let segments = self.inline_segments(&inline);
            let segments = if segments.is_empty() {
                vec![InlineBuffer::default()]
            } else {
                segments
            };
            let mut nested_parent = None;
            for segment in segments {
                let item_id = self.insert_text_node(block, Kind::Paragraph, None, segment)?;
                nested_parent = Some(item_id);
                items += 1;
            }
            let nested_parent = nested_parent.expect("a list item always creates a paragraph");
            for list in nested {
                self.render_list(
                    list,
                    nested_parent,
                    if list.name == "ol" {
                        ListStyle::Numbered
                    } else {
                        ListStyle::Bullet
                    },
                )?;
            }
        }

        if items == 0 {
            // Empty list containers are not useful document rows.
            self.document.delete(block).map_err(build_error)?;
            Ok(false)
        } else {
            Ok(true)
        }
    }

    fn flush_inline(
        &mut self,
        nodes: &[EnmlNode],
        parent: NodeId,
        kind: Kind,
        heading: Option<Heading>,
        ensure_empty: bool,
    ) -> Result<bool, EnmlError> {
        if !ensure_empty && !nodes_are_meaningful(nodes) {
            return Ok(false);
        }
        if let Some((todo_at, done)) = leading_todo(nodes) {
            let block = self
                .document
                .insert(
                    Parent::Node(parent),
                    Node::list_block().map_err(build_error)?,
                )
                .map_err(build_error)?;
            self.document
                .set_list_style(block, Some(ListStyle::Checkbox))
                .map_err(build_error)?;

            // Leading whitespace is layout around Evernote's control, not
            // note content. Everything after the control still goes through
            // the ordinary inline converter, preserving Unicode, marks and
            // links. A `<br>` creates another checkbox item in the same block.
            let mut segments = self.inline_segments(&nodes[todo_at + 1..]);
            if segments.is_empty() {
                segments.push(InlineBuffer::default());
            }
            for segment in segments {
                let item = self.insert_text_node(block, Kind::Paragraph, heading, segment)?;
                self.document.set_done(item, done).map_err(build_error)?;
            }
            return Ok(true);
        }
        let mut segments = self.inline_segments(nodes);
        if segments.is_empty() && ensure_empty {
            segments.push(InlineBuffer::default());
        }
        let rendered = !segments.is_empty();
        for segment in segments {
            self.insert_text_node(parent, kind, heading, segment)?;
        }
        Ok(rendered)
    }

    fn inline_segments(&mut self, nodes: &[EnmlNode]) -> Vec<InlineBuffer> {
        let mut segments = vec![InlineBuffer::default()];
        let state = InlineState::default();
        for node in nodes {
            self.collect_inline(node, &state, &mut segments);
        }
        segments
    }

    fn collect_inline(
        &mut self,
        node: &EnmlNode,
        state: &InlineState,
        segments: &mut Vec<InlineBuffer>,
    ) {
        match node {
            EnmlNode::Text(text) => segments
                .last_mut()
                .expect("inline collection starts with a segment")
                .append(text, state),
            EnmlNode::Element(element) if element.hidden() => {}
            EnmlNode::Element(element) if element.name == "en-crypt" => segments
                .last_mut()
                .expect("inline collection starts with a segment")
                .append(ENCRYPTED_PLACEHOLDER, state),
            EnmlNode::Element(element) if element.name == "en-todo" => {
                let checked = todo_checked(element);
                segments
                    .last_mut()
                    .expect("inline collection starts with a segment")
                    .append(if checked { "☑" } else { "☐" }, state);
                self.warnings.push(ImportWarning {
                    subject: None,
                    source: self.source.clone(),
                    code: Some(ImportWarningCode::InlineCheckboxSimplified),
                    arguments: Vec::new(),
                    message: "an inline Evernote checkbox was simplified".into(),
                });
            }
            EnmlNode::Element(element) if element.name == "br" => {
                segments.push(InlineBuffer::default());
            }
            EnmlNode::Element(element) => {
                let mut nested = state.clone();
                if let Some(mark) = mark_for(element) {
                    if !nested.marks.contains(&mark) {
                        nested.marks.push(mark);
                    }
                }
                if let Some(highlight) = highlight_for(element) {
                    nested.highlight = Some(highlight);
                }
                if let Some(script) = script_for(element) {
                    nested.script = Some(script);
                }

                let link_segment = segments.len() - 1;
                let link_start = segments[link_segment].text.len();
                // A short quotation is its words in quotation marks, which
                // is how the source showed it.
                let quoted = element.name == "q" && !textual_content(element).trim().is_empty();
                if quoted && let Some(current) = segments.last_mut() {
                    current.append("\u{201c}", &nested);
                }
                for child in &element.children {
                    self.collect_inline(child, &nested, segments);
                }
                if quoted && let Some(current) = segments.last_mut() {
                    current.append("\u{201d}", &nested);
                }
                if element.name == "a" {
                    self.finish_link(element, segments, link_segment, link_start);
                } else if !known_inline_or_block(&element.name)
                    && !element.has_element_child()
                    && !textual_content(element).trim().is_empty()
                {
                    self.warn_unknown(&element.name);
                } else if let Some(what) = left_out_media(element) {
                    if element.name == "img" {
                        self.place_picture_address(element, state, segments);
                    }
                    self.warn_resource(ImportWarningCode::EvernoteUnknownElement, &what);
                }
            }
        }
    }

    fn finish_link(
        &mut self,
        element: &EnmlElement,
        segments: &mut [InlineBuffer],
        first_segment: usize,
        start: usize,
    ) {
        let Some(href) = element.attribute("href").map(str::trim) else {
            return;
        };
        match href_class(href) {
            HrefClass::Allowed => {
                for (index, current) in segments.iter_mut().enumerate().skip(first_segment) {
                    let start = if index == first_segment { start } else { 0 };
                    let end = current.text.len();
                    if start < end {
                        current.links.push(LinkSpan {
                            start,
                            end,
                            target: href.to_owned(),
                        });
                    }
                }
            }
            HrefClass::Unsafe => self.warn_unknown("a"),
            HrefClass::Unsupported => {}
        }
    }

    fn insert_text_node(
        &mut self,
        parent: NodeId,
        kind: Kind,
        heading: Option<Heading>,
        inline: InlineBuffer,
    ) -> Result<NodeId, EnmlError> {
        let node = match kind {
            Kind::Quote => Node::quote(&inline.text),
            _ => Node::paragraph(&inline.text),
        }
        .map_err(build_error)?;
        let id = self
            .document
            .insert(Parent::Node(parent), node)
            .map_err(build_error)?;
        if let Some(heading) = heading {
            self.document
                .set_heading(id, Some(heading))
                .map_err(build_error)?;
        }
        for span in inline.marks {
            self.document
                .set_mark(id, span.start..span.end, span.mark, true)
                .map_err(build_error)?;
        }
        for span in inline.highlights {
            self.document
                .set_highlight(id, span.start..span.end, Some(&span.color))
                .map_err(build_error)?;
        }
        for span in inline.scripts {
            self.document
                .set_script(id, span.start..span.end, Some(span.script))
                .map_err(build_error)?;
        }
        for link in outermost_links(inline.links, &inline.text) {
            let label = inline
                .text
                .get(link.start..link.end)
                .unwrap_or_default()
                .to_owned();
            self.document
                .delete_text(id, link.start..link.end)
                .map_err(build_error)?;
            let attr = self.link_attr(&link.target, label);
            self.document
                .insert_pill(id, link.start, &attr)
                .map_err(build_error)?;
        }
        Ok(id)
    }

    fn warn_unknown(&mut self, element: &str) {
        self.warnings.push(ImportWarning {
            subject: None,
            source: self.source.clone(),
            code: Some(ImportWarningCode::EvernoteUnknownElement),
            arguments: Vec::new(),
            message: format!(
                "unsupported Evernote element <{}> was simplified",
                crate::resources::log_token(element)
            ),
        });
    }

    fn warn_once(&mut self, code: ImportWarningCode, message: &str) {
        if self
            .warnings
            .iter()
            .any(|warning| warning.code == Some(code))
        {
            return;
        }
        self.warnings.push(ImportWarning {
            subject: None,
            source: self.source.clone(),
            code: Some(code),
            arguments: Vec::new(),
            message: message.to_owned(),
        });
    }

    fn link_attr(&mut self, target: &str, label: String) -> Attr {
        if target
            .split_once(':')
            .is_some_and(|(scheme, _)| scheme.eq_ignore_ascii_case("evernote"))
            && let Some(context) = self.links
        {
            let Some(guid) = evernote_link_guid(target) else {
                return Attr::labelled("link", AttrValue::Url(target.to_owned()), label);
            };
            if let Some(document) = context.guids.resolve(context.file_index, &guid) {
                return Attr::labelled(
                    "document",
                    AttrValue::Document(DocumentReference::new(koru_core::DocumentId::from_uuid(
                        document.as_uuid(),
                    ))),
                    label,
                );
            }
            self.warn_once(
                ImportWarningCode::EvernoteLinkAmbiguous,
                "Evernote link target was missing or ambiguous",
            );
        }
        Attr::labelled("link", AttrValue::Url(target.to_owned()), label)
    }
}

fn nodes_are_meaningful(nodes: &[EnmlNode]) -> bool {
    nodes.iter().any(|node| match node {
        EnmlNode::Text(text) => !text.trim().is_empty(),
        EnmlNode::Element(element) => !element.hidden(),
    })
}

/// A checkbox is structural only when nothing visible precedes it in this
/// block. Hidden elements and whitespace-only text do not count as content.
fn leading_todo(nodes: &[EnmlNode]) -> Option<(usize, bool)> {
    for (index, node) in nodes.iter().enumerate() {
        match node {
            EnmlNode::Text(text) if text.trim().is_empty() => continue,
            EnmlNode::Element(element) if element.hidden() => continue,
            EnmlNode::Element(element) if element.name == "en-todo" => {
                return Some((index, todo_checked(element)));
            }
            _ => return None,
        }
    }
    None
}

fn todo_checked(element: &EnmlElement) -> bool {
    element
        .attribute("checked")
        .map(str::trim)
        .is_some_and(|value| {
            value.eq_ignore_ascii_case("true") || value == "1" || value.eq_ignore_ascii_case("yes")
        })
}

/// Whether a block holds anything a row could show.
fn has_content(element: &EnmlElement) -> bool {
    element.has_element_child() || !textual_content(element).trim().is_empty()
}

fn textual_content(element: &EnmlElement) -> String {
    fn append(nodes: &[EnmlNode], output: &mut String) {
        for node in nodes {
            match node {
                EnmlNode::Text(text) => output.push_str(text),
                EnmlNode::Element(element) if !element.hidden() => {
                    append(&element.children, output)
                }
                EnmlNode::Element(_) => {}
            }
        }
    }
    let mut output = String::new();
    append(&element.children, &mut output);
    output
}

fn collect_code_text(nodes: &[EnmlNode], output: &mut String) {
    for node in nodes {
        match node {
            EnmlNode::Text(text) => output.push_str(text),
            EnmlNode::Element(element) if element.hidden() => {}
            EnmlNode::Element(element) if element.name == "br" => output.push('\n'),
            EnmlNode::Element(element) if element.name == "en-crypt" => {
                output.push_str(ENCRYPTED_PLACEHOLDER)
            }
            EnmlNode::Element(element) => collect_code_text(&element.children, output),
        }
    }
}

fn is_block(element: &EnmlElement) -> bool {
    if clip::is_clip(element) {
        return true;
    }
    match element.name.as_str() {
        "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "blockquote" | "pre" | "ul" | "ol"
        | "hr" | "en-media" | "table" | "en-crypt" | "dl" | "dt" | "dd" => true,
        "code" => true,
        "img" => is_inline_picture(element),
        "div" => !element.style_value("display").is_some_and(|value| {
            matches!(
                value.to_ascii_lowercase().as_str(),
                "inline" | "inline-block"
            )
        }),
        _ if !known_inline_or_block(&element.name) => element
            .children
            .iter()
            .any(|child| matches!(child, EnmlNode::Element(child) if is_block(child))),
        _ => false,
    }
}

/// An `<img>` whose picture is in the markup itself. One that points at an
/// address is not this: the importer fetches nothing.
fn is_inline_picture(element: &EnmlElement) -> bool {
    element.name == "img"
        && element.attribute("src").is_some_and(|source| {
            source
                .trim_start()
                .get(..5)
                .is_some_and(|scheme| scheme.eq_ignore_ascii_case("data:"))
        })
}

/// An element that holds something other than text and is dropped without a
/// trace in the note: a picture at an address, a video, an embedded page.
/// Nothing in the note says it was there, so the log has to. The address is
/// never written, only the kind of address it is.
fn left_out_media(element: &EnmlElement) -> Option<String> {
    if !matches!(
        element.name.as_str(),
        "img" | "video" | "audio" | "object" | "embed" | "iframe" | "svg"
    ) || is_inline_picture(element)
    {
        return None;
    }
    let address = element
        .attribute("src")
        .or_else(|| element.attribute("data"));
    let kind = address
        .map(|address| match address.trim().split_once(':') {
            Some((scheme, _)) if scheme.len() <= 16 => {
                format!("a {} address", crate::resources::log_token(scheme))
            }
            _ => "a relative address".to_owned(),
        })
        .unwrap_or_else(|| "no address".to_owned());
    let outcome = if element.name == "img" && address.is_some_and(is_web_address) {
        "kept as a link"
    } else {
        "left out"
    };
    Some(format!(
        "<{}> with {kind} was {outcome}; nothing is fetched{}",
        element.name,
        left_out_detail(element, address)
    ))
}

/// What the log adds about a left-out element whose reason alone does not
/// say what to build: the attributes of one with no address, and what a
/// `data:` address that was not read as a picture says it holds. Names and
/// types only, cleaned for the log; never a value, an address or the data.
fn left_out_detail(element: &EnmlElement, address: Option<&str>) -> String {
    let Some(address) = address else {
        let mut names: Vec<String> = element
            .attributes
            .iter()
            .map(|(name, _)| crate::resources::log_token(name))
            .collect();
        names.sort();
        names.dedup();
        names.truncate(8);
        return if names.is_empty() {
            " (no attributes)".to_owned()
        } else {
            format!(" (attributes: {})", names.join(" "))
        };
    };
    let address = address.trim();
    let is_data = address
        .get(..5)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("data:"));
    if !is_data {
        return String::new();
    }
    let header = address[5..].split(',').next().unwrap_or("");
    let declared = header.split(';').next().unwrap_or("");
    let size = match address.len() {
        0..=1_024 => "under 1 KB",
        1_025..=102_400 => "under 100 KB",
        _ => "over 100 KB",
    };
    format!(
        " (declared {}, {size}, in the {} attribute)",
        crate::resources::log_token(declared),
        if element.attribute("src").is_some() {
            "src"
        } else {
            "data"
        }
    )
}

fn is_web_address(address: &str) -> bool {
    address.trim().split_once(':').is_some_and(|(scheme, _)| {
        scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")
    })
}

/// What Koru calls a drawing kept as a file.
const DRAWING_MIME: &str = "image/svg+xml";

fn inline_pending_hash(ordinal: usize) -> BlobHash {
    BlobHash(format!("pending-evernote-inline-{ordinal}"))
}

/// What a `data:` address in a note holds.
enum InlineData {
    /// A picture Koru shows, and the type its first bytes say it is.
    Picture(&'static str, Vec<u8>),
    /// An SVG drawing, kept as a file.
    Drawing(Vec<u8>),
}

/// The data a `data:` address holds, if it is something the importer keeps.
/// The error says why it was not, for the log; it never quotes the data.
fn inline_data(source: &str) -> Result<InlineData, String> {
    use base64::Engine as _;

    let (header, payload) = source
        .trim()
        .get(5..)
        .and_then(|rest| rest.split_once(','))
        .ok_or("its address has no data")?;
    let declared = crate::resources::log_token(header.split(';').next().unwrap_or(""));
    let base64 = header
        .rsplit(';')
        .next()
        .is_some_and(|encoding| encoding.trim().eq_ignore_ascii_case("base64"));
    if !base64 {
        // A drawing is text, and is often written into the address as text.
        let bytes = percent_decoded(payload);
        return if is_drawing(&bytes) {
            Ok(InlineData::Drawing(bytes))
        } else {
            Err(format!("{declared} data that is not Base64"))
        };
    }
    let compact: Vec<u8> = payload
        .bytes()
        .filter(|byte| !byte.is_ascii_whitespace())
        .collect();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(&compact)
        .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(&compact))
        .map_err(|_| format!("{declared} data whose Base64 is invalid"))?;
    match crate::resources::sniff_mime(&bytes) {
        Some(crate::icon::MIME) => crate::icon::to_png(&bytes)
            .map(|png| InlineData::Picture("image/png", png))
            .map_err(|why| format!("{declared} data that holds {why}")),
        Some(mime) if mime.starts_with("image/") => Ok(InlineData::Picture(mime, bytes)),
        Some(mime) => Err(format!("{declared} data that holds {mime}")),
        None if is_drawing(&bytes) => Ok(InlineData::Drawing(bytes)),
        None => Err(format!(
            "{declared} data that was not recognized as a picture: {}",
            crate::resources::describe_start(&bytes)
        )),
    }
}

/// Whether these bytes are an SVG drawing: text whose markup opens an `svg`
/// element near its start.
fn is_drawing(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(4096)];
    let head = String::from_utf8_lossy(head).to_ascii_lowercase();
    head.trim_start_matches('\u{feff}')
        .trim_start()
        .starts_with('<')
        && head.contains("<svg")
        && std::str::from_utf8(bytes).is_ok()
}

/// `%41` read as the byte it names; anything else is kept as it is.
fn percent_decoded(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        let named = (byte == b'%')
            .then(|| bytes.get(index + 1..index + 3))
            .flatten()
            .and_then(|pair| std::str::from_utf8(pair).ok())
            .and_then(|pair| u8::from_str_radix(pair, 16).ok());
        match named {
            Some(value) => {
                decoded.push(value);
                index += 3;
            }
            None => {
                decoded.push(byte);
                index += 1;
            }
        }
    }
    decoded
}

fn known_inline_or_block(name: &str) -> bool {
    matches!(
        name,
        "en-note"
            | "p"
            | "div"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "br"
            | "ul"
            | "ol"
            | "li"
            | "blockquote"
            | "pre"
            | "hr"
            | "strong"
            | "b"
            | "em"
            | "i"
            | "u"
            | "s"
            | "strike"
            | "del"
            | "code"
            | "a"
            | "span"
            | "font"
            | "sup"
            | "sub"
            | "cite"
            | "var"
            | "samp"
            | "kbd"
            | "tt"
            | "dfn"
            | "q"
            // An abbreviation's long form and an insertion's history have
            // no place in Koru's text: the words themselves are kept.
            | "abbr"
            | "acronym"
            | "ins"
            | "caption"
            // No size or direction in Koru's text: the words are kept as
            // they are, and nothing is lost that a reader would look for.
            | "small"
            | "big"
            | "bdo"
            | "dl"
            | "dt"
            | "dd"
            | "center"
            | "en-media"
            | "table"
            | "thead"
            | "tbody"
            | "tfoot"
            | "tr"
            | "th"
            | "td"
            | "en-crypt"
    )
}

fn table_rows(table: &EnmlElement) -> Vec<Vec<&EnmlElement>> {
    fn collect<'a>(element: &'a EnmlElement, rows: &mut Vec<Vec<&'a EnmlElement>>) {
        for child in &element.children {
            let EnmlNode::Element(child) = child else {
                continue;
            };
            match child.name.as_str() {
                "tr" => rows.push(
                    child
                        .children
                        .iter()
                        .filter_map(|cell| match cell {
                            EnmlNode::Element(cell)
                                if matches!(cell.name.as_str(), "td" | "th") =>
                            {
                                Some(cell)
                            }
                            _ => None,
                        })
                        .collect(),
                ),
                "thead" | "tbody" | "tfoot" => collect(child, rows),
                _ => {}
            }
        }
    }
    let mut rows = Vec::new();
    collect(table, &mut rows);
    rows
}

fn attribute_span(cell: &EnmlElement, name: &str) -> usize {
    cell.attribute(name)
        .and_then(|value| value.trim().parse().ok())
        .unwrap_or(1)
}

fn gfm_cell_text(cell: &EnmlElement) -> String {
    fn append(nodes: &[EnmlNode], output: &mut String) {
        for node in nodes {
            match node {
                EnmlNode::Text(text) => output.push_str(text),
                EnmlNode::Element(element) if element.hidden() => {}
                EnmlNode::Element(element) if element.name == "br" => output.push_str("<br>"),
                EnmlNode::Element(element) if element.name == "en-crypt" => {
                    output.push_str(ENCRYPTED_PLACEHOLDER)
                }
                EnmlNode::Element(element) => append(&element.children, output),
            }
        }
    }
    let mut text = String::new();
    append(&cell.children, &mut text);
    text.trim()
        .replace('\\', "\\\\")
        .replace('|', "\\|")
        .replace("\r\n", "<br>")
        .replace(['\r', '\n'], "<br>")
}

fn contains_modern_task_payload(element: &EnmlElement) -> bool {
    let name = element.name.to_ascii_lowercase();
    if name == "task" || name.starts_with("en-task") {
        return true;
    }
    if element.attributes.iter().any(|(key, value)| {
        let key = key.to_ascii_lowercase();
        let value = value.to_ascii_lowercase();
        key.contains("evernote-task")
            || key.starts_with("data-task")
            || value.contains("evernote-task")
            || value.contains("en-task")
    }) {
        return true;
    }
    element.children.iter().any(|child| match child {
        EnmlNode::Element(child) => contains_modern_task_payload(child),
        EnmlNode::Text(_) => false,
    })
}

fn evernote_link_guid(target: &str) -> Option<String> {
    let mut candidates = target
        .split(|character: char| matches!(character, '/' | '?' | '#' | '&' | '='))
        .map(str::trim)
        .filter(|segment| is_evernote_guid(segment))
        .map(str::to_ascii_lowercase)
        .collect::<Vec<_>>();
    candidates.sort();
    candidates.dedup();
    (candidates.len() == 1).then(|| candidates.remove(0))
}

fn is_evernote_guid(value: &str) -> bool {
    let groups = [8, 4, 4, 4, 12];
    let parts = value.split('-').collect::<Vec<_>>();
    parts.len() == groups.len()
        && parts.iter().zip(groups).all(|(part, width)| {
            part.len() == width && part.bytes().all(|byte| byte.is_ascii_hexdigit())
        })
}

fn pending_hash(spool: usize) -> BlobHash {
    BlobHash(format!("pending-evernote-resource-{spool}"))
}

fn generated_filename(note: usize, resource: usize, mime: &str) -> String {
    let extension = extension_for_mime(mime);
    format!("attachment-{}-{}.{}", note + 1, resource + 1, extension)
}

fn extension_for_mime(mime: &str) -> &'static str {
    match mime.to_ascii_lowercase().as_str() {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/x-icon" => "ico",
        "image/svg+xml" => "svg",
        "application/pdf" => "pdf",
        "text/plain" => "txt",
        "text/html" => "html",
        "application/zip" => "zip",
        _ => "bin",
    }
}

fn mark_for(element: &EnmlElement) -> Option<Mark> {
    match element.name.as_str() {
        "strong" | "b" => Some(Mark::Bold),
        "em" | "i" | "cite" | "var" | "dfn" => Some(Mark::Italic),
        "u" => Some(Mark::Underline),
        "s" | "strike" | "del" => Some(Mark::Strike),
        "code" | "samp" | "kbd" | "tt" => Some(Mark::Code),
        _ => None,
    }
}

fn script_for(element: &EnmlElement) -> Option<Script> {
    match element.name.as_str() {
        "sup" => Some(Script::Super),
        "sub" => Some(Script::Sub),
        _ => None,
    }
}

fn highlight_for(element: &EnmlElement) -> Option<String> {
    let raw = element
        .style_value("background-color")
        .or_else(|| element.style_value("background"))
        .or_else(|| element.attribute("bgcolor"))?;
    let normalized = raw
        .trim()
        .to_ascii_lowercase()
        .chars()
        .filter(|character| !character.is_ascii_whitespace())
        .collect::<String>();
    let token = match normalized.as_str() {
        "yellow" | "#ffff00" | "#fff2cc" | "#fff8b8" | "rgb(255,255,0)" => "yellow",
        "green" | "lime" | "#008000" | "#00ff00" | "#d9ead3" | "rgb(0,255,0)" => "green",
        "blue" | "#0000ff" | "#cfe2f3" | "rgb(0,0,255)" => "blue",
        "pink" | "fuchsia" | "magenta" | "#ffc0cb" | "#ff00ff" | "#ead1dc" | "rgb(255,0,255)" => {
            "pink"
        }
        _ => return None,
    };
    Some(token.to_owned())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HrefClass {
    Allowed,
    Unsafe,
    Unsupported,
}

fn href_class(href: &str) -> HrefClass {
    let Some((scheme, _)) = href.split_once(':') else {
        return HrefClass::Unsupported;
    };
    match scheme.to_ascii_lowercase().as_str() {
        "http" | "https" | "mailto" | "tel" | "evernote" => HrefClass::Allowed,
        "javascript" | "data" | "file" | "vbscript" => HrefClass::Unsafe,
        _ => HrefClass::Unsupported,
    }
}

/// Compact human-readable details from an `<en-media>` tag whose resource was
/// missing from the Evernote export (e.g. `image/png, 16×16, alt: "icon", hash: 8a3f9c12`).
pub(super) fn media_detail(element: &EnmlElement) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(mime) = element
        .attribute("type")
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        parts.push(crate::resources::log_token(mime));
    }
    let width = element
        .attribute("width")
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let height = element
        .attribute("height")
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let (Some(w), Some(h)) = (width, height) {
        parts.push(format!("{w}×{h}"));
    }
    if let Some(label) = element
        .attribute("alt")
        .or_else(|| element.attribute("title"))
        .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|s| !s.is_empty())
    {
        let mut short: String = label.chars().take(60).collect();
        if label.chars().count() > 60 {
            short.push('…');
        }
        parts.push(format!("alt: \"{short}\""));
    }
    match element
        .attribute("hash")
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
    {
        Some(hash) => {
            let short: String = hash.chars().take(8).collect();
            parts.push(format!("hash: {short}"));
        }
        None => parts.push("no hash".to_owned()),
    }
    (!parts.is_empty()).then(|| parts.join(", "))
}

fn resource_detail(resource: &NoteResource) -> Option<String> {
    let mut parts = Vec::new();
    if !resource.mime.trim().is_empty() {
        parts.push(crate::resources::log_token(&resource.mime));
    }
    if let (Some(w), Some(h)) = (resource.width, resource.height) {
        parts.push(format!("{w}×{h}"));
    }
    if let Some(name) = resource
        .filename
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        parts.push(format!("file: \"{name}\""));
    }
    if let Some(hash) = resource
        .md5
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let short: String = hash.chars().take(8).collect();
        parts.push(format!("hash: {short}"));
    }
    (!parts.is_empty()).then(|| parts.join(", "))
}

pub(super) fn missing_placeholder(detail: Option<&str>) -> String {
    match detail {
        Some(detail) if !detail.is_empty() => {
            format!("Attachment missing from Evernote export ({detail})")
        }
        _ => "Attachment missing from Evernote export".to_owned(),
    }
}

#[cfg(test)]
mod tests;
