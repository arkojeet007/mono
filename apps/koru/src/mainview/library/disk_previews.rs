// SPDX-License-Identifier: MPL-2.0

//! **An external folder's previews, read off the frame thread** (Library
//! PLAN.final rung 6): what the card of a file on disk draws — a text file's
//! first lines, laid out as a page's miniature is, and a picture's
//! thumbnail.
//!
//! The Library's own previews come from the store's read model
//! ([`super::previews`]); a file in an attached folder is in no read model,
//! so its card is made from the file. The rules are the same ones:
//!
//! - **Only the cards in view are asked for**
//!   ([`crate::library_page::LibraryPage::disk_in_view`]).
//! - **One worker at a time.** What is wanted while it runs waits for it; its
//!   answers arrive one by one, so a card fills in as its file is read.
//! - **Asked again when the file's size moves, or its folder comes in
//!   front** ([`DiskPreviews::refresh`]). An answer carries the file's
//!   revision; one that did not move changes nothing drawn.
//! - **Nothing is fetched to this device.** The page asks only for files its
//!   listing says are here, and a text file is read through the gateway, as
//!   opening it reads it.
//!
//! `KORU_LIBRARY_DEBUG` logs each batch's counts and milliseconds; never a
//! name, a path or a text.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, mpsc};
use std::time::Instant;

use koru_api_client::directory_roots::{DirectoryTarget, READ_SCOPE};
use koru_core::DocumentId;
use koru_import_markdown::{Block, TextKind};
use koru_store_wire::previews::{DocumentPreview, PreviewNode};
use vello::peniko::{Blob, ImageAlphaType, ImageBrush, ImageData, ImageFormat};

use crate::library_page::{DiskPreview, DiskWant};

/// The most of a text file a card reads into its miniature: a first screen.
const TEXT_BYTES: usize = 4 * 1024;
/// The most blocks a card lays out, as a page's card asks the store for.
const TEXT_NODES: usize = super::previews::PAGE_NODES;
/// The most lines of a plain text file one block of its card holds.
const PLAIN_LINES: usize = 12;
/// A thumbnail's longer side, in pixels: twice a wide card's preview area.
const THUMBNAIL_PX: u32 = 640;
/// The most pixels a picture may have for a card to decode it: decoding
/// holds every pixel in memory before the thumbnail is made.
const MAX_PICTURE_PIXELS: u64 = 64_000_000;
/// The most cards one worker reads before the next batch is decided.
const BATCH: usize = 24;

/// What the worker made of one file.
enum Made {
    Text(DocumentPreview),
    Picture {
        revision: String,
        width: u32,
        height: u32,
        rgba: Vec<u8>,
    },
    /// Nothing to draw: the file could not be read, is empty, or is not a
    /// picture this build decodes. Its card keeps its icon.
    Nothing,
}

type Answer = (DocumentId, Made);

#[derive(Default)]
pub struct DiskPreviews {
    texts: HashMap<DocumentId, Arc<DocumentPreview>>,
    thumbnails: HashMap<DocumentId, (String, Arc<ImageBrush>)>,
    /// Asked since the last refresh, by item and by the size it had then.
    asked: HashSet<(DocumentId, u64)>,
    /// Wanted while the worker was busy.
    queued: Vec<DiskWant>,
    inflight: Option<(mpsc::Receiver<Answer>, Instant, usize)>,
}

impl DiskPreviews {
    /// The first lines `item` has, if they have been read.
    pub fn text(&self, item: DocumentId) -> Option<Arc<DocumentPreview>> {
        self.texts.get(&item).cloned()
    }

    /// The thumbnail `item` has, with the revision it was made from.
    pub fn thumbnail(&self, item: DocumentId) -> Option<(String, Arc<ImageBrush>)> {
        self.thumbnails.get(&item).cloned()
    }

    /// **Any file may have changed**: the next want asks again. What is
    /// drawn is kept until its answer arrives.
    pub fn refresh(&mut self) {
        self.asked.clear();
    }

    /// The cards in view want these; read the ones not yet asked. Answers
    /// whether a worker started.
    pub fn want(&mut self, wanted: &[DiskWant]) -> bool {
        let fresh: Vec<DiskWant> = wanted
            .iter()
            .filter(|want| !self.asked.contains(&(want.id, want.bytes)))
            .cloned()
            .collect();
        if fresh.is_empty() {
            return false;
        }
        if self.inflight.is_some() {
            for want in fresh {
                if !self.queued.iter().any(|queued| queued.id == want.id) {
                    self.queued.push(want);
                }
            }
            return false;
        }
        self.start(fresh)
    }

    fn start(&mut self, mut wanted: Vec<DiskWant>) -> bool {
        // Unit tests never start a transport.
        if cfg!(test) {
            return false;
        }
        if wanted.len() > BATCH {
            self.queued.extend(wanted.split_off(BATCH));
        }
        for want in &wanted {
            self.asked.insert((want.id, want.bytes));
        }
        let asked = wanted.len();
        let root = crate::search::gateway_root();
        let (send, receive) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("koru-disk-previews".into())
            .spawn(move || {
                let scopes = &[READ_SCOPE];
                let client = match root {
                    Some(root) => koru_api_client::Client::connect_at_first_party(
                        koru_channel::segment(),
                        root,
                        scopes,
                    ),
                    None => koru_api_client::Client::connect_first_party(
                        koru_channel::segment(),
                        scopes,
                    ),
                };
                let Ok(client) = client else {
                    return;
                };
                for want in wanted {
                    let made = match want.preview {
                        DiskPreview::Text => read_text(&client, &want),
                        DiskPreview::Picture => read_picture(&client, &want.target),
                        DiskPreview::Icon => Made::Nothing,
                    };
                    if send.send((want.id, made)).is_err() {
                        return;
                    }
                }
            });
        if spawned.is_ok() {
            self.inflight = Some((receive, Instant::now(), asked));
            true
        } else {
            false
        }
    }

    /// Take the answers that have arrived, and start what waited once the
    /// worker is done. Answers whether a card has something new to draw.
    pub fn poll(&mut self) -> bool {
        let Some((receive, started, asked)) = &self.inflight else {
            return false;
        };
        let mut arrived = Vec::new();
        let mut done = false;
        loop {
            match receive.try_recv() {
                Ok(answer) => arrived.push(answer),
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    done = true;
                    break;
                }
            }
        }
        if done && super::library_debug() {
            eprintln!(
                "[library] disk previews: read {asked} in {} ms",
                started.elapsed().as_millis()
            );
        }
        let mut changed = false;
        for (item, made) in arrived {
            changed |= self.take(item, made);
        }
        if done {
            self.inflight = None;
            let queued = std::mem::take(&mut self.queued);
            if !queued.is_empty() {
                self.want(&queued);
            }
        }
        changed
    }

    fn take(&mut self, item: DocumentId, made: Made) -> bool {
        match made {
            Made::Text(preview) => {
                let same = self
                    .texts
                    .get(&item)
                    .is_some_and(|had| had.revision == preview.revision);
                if same {
                    return false;
                }
                self.texts.insert(item, Arc::new(preview));
                true
            }
            Made::Picture {
                revision,
                width,
                height,
                rgba,
            } => {
                let same = self
                    .thumbnails
                    .get(&item)
                    .is_some_and(|(had, _)| *had == revision);
                if same {
                    return false;
                }
                let pixels = ImageBrush::new(ImageData {
                    data: Blob::new(Arc::new(rgba)),
                    format: ImageFormat::Rgba8,
                    alpha_type: ImageAlphaType::Alpha,
                    width,
                    height,
                });
                self.thumbnails.insert(item, (revision, Arc::new(pixels)));
                true
            }
            Made::Nothing => false,
        }
    }

    /// Whether a worker is out — the maintenance loop's reason to wake.
    pub fn busy(&self) -> bool {
        self.inflight.is_some()
    }
}

/// A text file's first lines, read as opening it reads it.
fn read_text(client: &koru_api_client::Client, want: &DiskWant) -> Made {
    let Ok(file) = client.directory_roots().read_file(&want.target) else {
        return Made::Nothing;
    };
    let text = String::from_utf8_lossy(&file.bytes);
    let nodes = text_nodes(first_screen(&text), want.markdown);
    // Only the root: nothing on the page to draw.
    if nodes.len() <= 1 {
        return Made::Nothing;
    }
    Made::Text(DocumentPreview {
        document: koru_store_core::ids::DocumentId::from_uuid(want.id.as_uuid()),
        revision: file.fingerprint,
        modified_at: 0,
        nodes,
    })
}

/// A picture's thumbnail. The gateway answers where the file is — it checks
/// the path against the attached folder — and the pixels are read here, on
/// this worker: a picture is not text, and is never sent as it.
fn read_picture(client: &koru_api_client::Client, target: &DirectoryTarget) -> Made {
    let path = client
        .directory_roots()
        .external_path(target)
        .ok()
        .and_then(|path| path.to_path_buf().ok());
    let Some(path) = path else {
        return Made::Nothing;
    };
    let Ok(metadata) = std::fs::metadata(&path) else {
        return Made::Nothing;
    };
    if !metadata.is_file() || metadata.len() > super::MAX_PICTURE_BYTES {
        return Made::Nothing;
    }
    let revision = format!("{}:{:?}", metadata.len(), metadata.modified().ok());
    let Ok(bytes) = std::fs::read(&path) else {
        return Made::Nothing;
    };
    let Some(small) = thumbnail(&bytes) else {
        return Made::Nothing;
    };
    let (width, height) = small.dimensions();
    if width == 0 || height == 0 {
        return Made::Nothing;
    }
    Made::Picture {
        revision,
        width,
        height,
        rgba: small.into_raw(),
    }
}

/// A picture's bytes as a thumbnail, or `None` when this build does not
/// decode them or the picture is too large to decode for a card.
fn thumbnail(bytes: &[u8]) -> Option<image::RgbaImage> {
    let reader = || {
        image::ImageReader::new(std::io::Cursor::new(bytes))
            .with_guessed_format()
            .ok()
    };
    let (width, height) = reader()?.into_dimensions().ok()?;
    if u64::from(width) * u64::from(height) > MAX_PICTURE_PIXELS {
        return None;
    }
    let decoded = reader()?.decode().ok()?;
    Some(decoded.thumbnail(THUMBNAIL_PX, THUMBNAIL_PX).to_rgba8())
}

/// The start of `text` a card reads: at most [`TEXT_BYTES`], cut at the last
/// whole line, so a block is never cut in two and no character is split.
fn first_screen(text: &str) -> &str {
    if text.len() <= TEXT_BYTES {
        return text;
    }
    let mut end = TEXT_BYTES;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    match text[..end].rfind('\n') {
        Some(line) if line > 0 => &text[..line],
        _ => &text[..end],
    }
}

fn node(depth: usize, kind: &str, text: String) -> PreviewNode {
    PreviewNode {
        depth,
        kind: kind.to_owned(),
        text,
        heading: None,
        list_style: None,
        done: false,
        blob: None,
        mime: None,
        place: None,
    }
}

/// **A file's text as the blocks a page's miniature draws**: a root with no
/// title — the card says the file's name under it — then its first blocks.
/// Markdown through the parser import and paste share, so a heading is a
/// heading and a list a list; any other text as its paragraphs, each line
/// kept a line.
pub(super) fn text_nodes(text: &str, markdown: bool) -> Vec<PreviewNode> {
    let mut nodes = vec![node(0, "document", String::new())];
    if markdown {
        for block in koru_import_markdown::parse(text) {
            if nodes.len() > TEXT_NODES {
                break;
            }
            match block {
                Block::Text(block) => {
                    if block.text.trim().is_empty() {
                        continue;
                    }
                    let mut made = node(
                        1 + block.list.map_or(0, |list| usize::from(list.depth)),
                        "paragraph",
                        block.text,
                    );
                    made.heading = block.heading.map(|heading| heading.level());
                    // A marker where an item begins; its later paragraphs
                    // sit under it without one.
                    if block.item.is_some() && !matches!(block.kind, TextKind::Code { .. }) {
                        made.list_style = match block.task {
                            Some(_) => Some("checkbox".to_owned()),
                            None => block.list.map(|list| list.style.as_str().to_owned()),
                        };
                    }
                    made.done = block.task == Some(true);
                    nodes.push(made);
                }
                Block::Table(_) => nodes.push(node(1, "table", String::new())),
                Block::Image(_) => nodes.push(node(1, "image", String::new())),
                Block::Rule => nodes.push(node(1, "divider", String::new())),
                Block::CalloutStart { .. } | Block::CalloutEnd => {}
            }
        }
        return nodes;
    }
    let mut lines: Vec<&str> = Vec::new();
    let flush = |lines: &mut Vec<&str>, nodes: &mut Vec<PreviewNode>| {
        if !lines.is_empty() {
            nodes.push(node(1, "paragraph", lines.join("\n")));
            lines.clear();
        }
    };
    for line in text.lines() {
        if nodes.len() > TEXT_NODES {
            break;
        }
        if line.trim().is_empty() {
            flush(&mut lines, &mut nodes);
            continue;
        }
        lines.push(line.trim_end());
        if lines.len() == PLAIN_LINES {
            flush(&mut lines, &mut nodes);
        }
    }
    flush(&mut lines, &mut nodes);
    nodes
}

#[cfg(test)]
mod tests;
