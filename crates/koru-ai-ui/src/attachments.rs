// SPDX-License-Identifier: MPL-2.0

//! Pictures and files in the chat (chat-attachments R1–R4): the composer's
//! strip, the pills on a sent message, the threads that read,
//! store and decode them, the shared viewer a picture opens in
//! (`koru_ui::media_viewer`, ADR-482), and the host request for a sent file.
//!
//! **Only allowed types get in** (D16, ADR-481). A copied file whose name is
//! off the allowlist is never added — the status line names its type — and
//! the service checks the name and the content again when it stores one.
//!
//! **Nothing here runs on the window thread but bookkeeping and drawing.**
//! The clipboard is read on `koru-clipboard`'s worker, an upload goes out on
//! `koru-ai-upload` (one job at a time, its own API client, so a 20 MB upload
//! never delays the reader), and a thumbnail is decoded on `koru-ai-thumbs`.
//! Their answers come back as [`Event`]s the surface drains on its
//! maintenance tick; the window thread lays tiles out from sizes it already
//! knows and draws brushes it already has. A picture opened in the viewer is
//! fetched and decoded, with its mips, on `koru-ai-thumbs` too, and opened in
//! an external app from a copy written on a helper thread. A sent file asks
//! the host for an in-window preview and Save As.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use koru_ai_core::attachments::{AttachmentFamily, allowed_type, extension_of, screenshot_name};
use koru_ai_core::{
    AttachmentKind, AttachmentSource, ChatAttachment, ChatAttachmentId, ChatId, WorkspaceFileOrigin,
};
use koru_ai_wire::{Failure, attachment_codes};
use koru_draw::geometry::Rect;
use koru_draw::icons;
use koru_draw::scene;
use koru_draw::text::TextEngine;
use koru_i18n::{Key, Lang};
use koru_ui::label_chip::{LabelChip, Lead, Size, State};
use koru_ui::media_viewer::{
    Action as ViewerAction, ActionSet, MediaViewer, Outcome as ViewerOutcome, Stage, ViewerImage,
    ViewerOptions, ViewerSemantics, WheelAxis, ZoomKey,
};
use vello::Scene;
use vello::kurbo::Affine;
use winit::event::MouseScrollDelta;
use winit::keyboard::{Key as KeyPress, ModifiersState};
use winit::window::CursorIcon;

use super::{Brought, COMPOSER_PAD_TOP, COMPOSER_PAD_X, ChatSurface, LoadedImage, agents};

/// Sent pills use the same row gap and maximum width as composer chips.
pub(crate) const TILE_GAP: f32 = crate::composer_band::GAP;
/// Square rounded thumbnail for pasted/attached images in the composer.
pub(crate) const COMPOSER_IMAGE_SIZE: f32 = 56.0;
const COMPOSER_IMAGE_RADIUS: f32 = 10.0;
const COMPOSER_IMAGE_REMOVE: f32 = 18.0;
/// Sent image previews in chat messages, shown above the user's bubble.
pub(crate) const SENT_IMAGE_MAX_W: f32 = 280.0;
pub(crate) const SENT_IMAGE_MAX_H: f32 = 200.0;
const MULTI_IMAGE_MAX_W: f32 = 148.0;
const MULTI_IMAGE_MAX_H: f32 = 128.0;
/// Minimum clickable frame side for very tiny image previews so a small icon
/// stays easy to click while drawing centered at 1:1 without upscaling.
const SENT_IMAGE_MIN_HIT: f32 = 36.0;
pub(crate) const SENT_IMAGE_RADIUS: f32 = 12.0;
pub(crate) const IMAGE_BUBBLE_GAP: f32 = 6.0;
/// The long edge a decoded thumbnail is kept at: enough for a sharp tile on
/// a high-density screen, small enough to keep many.
const THUMB_EDGE: u32 = 512;
/// How much decoded thumbnail a window keeps.
const THUMB_CACHE_BYTES: usize = 64 * 1024 * 1024;
/// How long a thumbnail that could not be read waits before it is asked
/// for again.
const THUMB_RETRY: Duration = Duration::from_secs(30);

/// Where one attachment of the draft stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DraftState {
    /// Being stored by the AI service; the tile is dimmed.
    Storing,
    Stored,
    /// Refused or not stored; the tile is red, and the reason was said.
    Failed {
        retryable: bool,
    },
}

/// One attachment of the message being written.
#[derive(Clone, Debug)]
pub(crate) struct Draft {
    pub id: ChatAttachmentId,
    pub file_name: String,
    pub source: AttachmentSource,
    pub kind: AttachmentKind,
    /// Width and height, for a picture's tile before the service answers.
    pub size: Option<(u32, u32)>,
    pub byte_count: u64,
    pub state: DraftState,
    /// Kept until it is stored, so a failed store can be tried again with
    /// the same id.
    pub bytes: Option<bytes::Bytes>,
    /// A copied file's path, read on the upload thread — its size checked
    /// first — and kept, like `bytes`, so a failed store can be tried again.
    pub path: Option<PathBuf>,
    /// A local path is delivered to an agent as a reference, without reading
    /// or copying bytes. It is retained for retry and recall.
    pub reference_path: Option<String>,
    pub origin: Option<WorkspaceFileOrigin>,
}

impl Draft {
    /// Opening from the composer's chip is a double-click action. A local
    /// folder goes to the desktop file manager; a copied picture goes through
    /// the same in-window viewer as a sent picture or Mermaid diagram.
    fn double_click_target(&self) -> Option<StripOpen> {
        if matches!(self.state, DraftState::Failed { .. }) {
            return None;
        }
        match self.kind {
            AttachmentKind::Folder => self
                .reference_path
                .as_ref()
                .map(|path| StripOpen::Folder(PathBuf::from(path))),
            AttachmentKind::Image | AttachmentKind::File
                if (self.kind == AttachmentKind::Image || picture_name(&self.file_name))
                    && (self.bytes.is_some()
                        || self.path.is_some()
                        || self.reference_path.is_some()
                        || self.state == DraftState::Stored) =>
            {
                Some(StripOpen::Picture(
                    self.tile(),
                    self.bytes.clone(),
                    self.path.clone(),
                ))
            }
            AttachmentKind::Image | AttachmentKind::File => None,
        }
    }

    /// Whether this draft renders as a visual square image thumbnail in the
    /// composer rather than a text filename chip.
    pub(crate) fn is_image_thumb(&self) -> bool {
        self.kind == AttachmentKind::Image
    }

    /// Keep both ends of a long name visible in the composer chip. The full
    /// name remains on the draft for storage, sending and opening the file.
    pub(crate) fn chip_label(&self) -> std::borrow::Cow<'_, str> {
        chip_label(&self.file_name, self.kind)
    }

    /// A fresh staged copy requested from a sent attachment. Its bytes stay
    /// at the AI service; only metadata and a pending id enter the window.
    pub(crate) fn restaged(source: &ChatAttachment, id: ChatAttachmentId) -> Self {
        Self {
            id,
            file_name: source.file_name.clone(),
            source: source.source,
            kind: source.kind,
            size: source.dimensions,
            byte_count: source.byte_count,
            state: DraftState::Storing,
            bytes: None,
            path: None,
            reference_path: source.reference_path.clone(),
            origin: source.origin.clone(),
        }
    }

    /// A pasted bitmap, named the way a screenshot file is.
    pub(crate) fn pasted(png: koru_clipboard::PngBitmap, now: std::time::SystemTime) -> Self {
        Self {
            id: ChatAttachmentId::new(),
            file_name: screenshot_name(now),
            source: AttachmentSource::Clipboard,
            kind: AttachmentKind::Image,
            size: Some((png.width, png.height)),
            byte_count: png.bytes.len() as u64,
            state: DraftState::Storing,
            bytes: Some(png.bytes.into()),
            path: None,
            reference_path: None,
            origin: None,
        }
    }

    /// A pasted text of more than a line. The agent reads it as a file.
    pub(crate) fn pasted_text(text: String, file_name: String) -> Self {
        Self {
            id: ChatAttachmentId::new(),
            file_name,
            source: AttachmentSource::Clipboard,
            kind: AttachmentKind::File,
            size: None,
            byte_count: text.len() as u64,
            state: DraftState::Storing,
            bytes: Some(text.into()),
            path: None,
            reference_path: None,
            origin: None,
        }
    }

    /// A copied file, allowed by its name. Nothing is read here: its size
    /// and bytes are the upload thread's to find out. A picture's tile
    /// shows the picture once the service has made its thumbnail.
    pub(crate) fn from_path(path: PathBuf, source: AttachmentSource) -> Self {
        let file_name = file_name_of(&path);
        let picture = allowed_type(&file_name)
            .is_some_and(|allowed| allowed.family == AttachmentFamily::Picture);
        Self {
            id: ChatAttachmentId::new(),
            file_name,
            source,
            kind: if picture {
                AttachmentKind::Image
            } else {
                AttachmentKind::File
            },
            size: None,
            byte_count: 0,
            state: DraftState::Storing,
            bytes: None,
            path: Some(path),
            reference_path: None,
            origin: None,
        }
    }

    /// A file or folder whose absolute path is sent to an agent as context.
    pub(crate) fn reference(path: PathBuf, kind: AttachmentKind) -> Self {
        let file_name = file_name_of(&path);
        Self {
            id: ChatAttachmentId::new(),
            file_name,
            source: AttachmentSource::Path,
            kind,
            size: None,
            byte_count: 0,
            state: DraftState::Storing,
            bytes: None,
            path: None,
            reference_path: Some(path.to_string_lossy().into_owned()),
            origin: None,
        }
    }

    /// A selected file being granted, imported, and copied through Files.
    /// It owns no local bytes in the composer; the Store import is the source.
    pub(crate) fn workspace_pending(id: ChatAttachmentId, path: &std::path::Path) -> Self {
        Self {
            id,
            file_name: file_name_of(path),
            source: AttachmentSource::Workspace,
            kind: AttachmentKind::File,
            size: None,
            byte_count: 0,
            state: DraftState::Storing,
            bytes: None,
            path: None,
            reference_path: None,
            origin: None,
        }
    }

    /// Whether a failed store can be tried again: its bytes, or the file
    /// they come from, are still here.
    pub(crate) fn can_retry(&self) -> bool {
        self.bytes.is_some() || self.path.is_some() || self.reference_path.is_some()
    }

    pub(crate) fn tile(&self) -> Tile {
        Tile {
            id: self.id,
            kind: self.kind,
            source: self.source,
            reference_path: self.reference_path.clone(),
            size: self.size,
            name: self.file_name.clone(),
            byte_count: self.byte_count,
            chip_width: 0.0,
        }
    }
}

enum StripOpen {
    Picture(Tile, Option<bytes::Bytes>, Option<PathBuf>),
    Folder(PathBuf),
}

/// One picture the viewer can step to: its tile, and the bytes or the file
/// it is read from when it has them — a draft's, before it is sent.
pub(crate) type GalleryPicture = (Tile, Option<bytes::Bytes>, Option<PathBuf>);

fn picture_name(name: &str) -> bool {
    allowed_type(name).is_some_and(|allowed| allowed.family == AttachmentFamily::Picture)
}

/// The last part of a path, as the attachment's name.
fn file_name_of(path: &std::path::Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// How a file opens from the chat: text and source code as a `.txt` copy, so
/// a click never runs a script or opens a browser (D12); anything else under
/// its own name.
pub(crate) fn open_as(file_name: &str) -> koru_window::OpenAs {
    if allowed_type(file_name).is_some_and(|allowed| allowed.family.opens_as_text()) {
        koru_window::OpenAs::Text
    } else {
        koru_window::OpenAs::AsIs
    }
}

/// The paths a paste may attach, and the types it may not: the allowlist
/// asked by name (D16). Each refused file is named by its extension, or by
/// its name when it has none.
pub(crate) fn sort_by_allowlist(paths: Vec<PathBuf>) -> (Vec<PathBuf>, Vec<String>) {
    let mut allowed = Vec::new();
    let mut refused = Vec::new();
    for path in paths {
        let name = file_name_of(&path);
        if allowed_type(&name).is_some() {
            allowed.push(path);
        } else {
            refused.push(match extension_of(&name) {
                Some(extension) => format!(".{extension}"),
                None => name,
            });
        }
    }
    (allowed, refused)
}

/// The one line for the files a paste did not attach: *.exe files can't be
/// attached.*, or *3 files weren't attached: .exe, .zip.*
pub(crate) fn refused_line(refused: &[String], lang: Lang) -> Option<String> {
    match refused {
        [] => None,
        [one] => Some(koru_i18n::fill(
            koru_i18n::t(lang, Key::AiAttachmentTypeRefused),
            &[one],
        )),
        many => {
            let mut types: Vec<&str> = many.iter().map(String::as_str).collect();
            types.dedup();
            Some(koru_i18n::fill(
                koru_i18n::t(lang, Key::AiAttachmentsTypeRefused),
                &[&many.len().to_string(), &types.join(", ")],
            ))
        }
    }
}

/// A sent attachment and the width of its one-line pill.
#[derive(Clone, Debug)]
pub(crate) struct Tile {
    pub id: ChatAttachmentId,
    pub kind: AttachmentKind,
    pub source: AttachmentSource,
    pub reference_path: Option<String>,
    pub size: Option<(u32, u32)>,
    pub name: String,
    /// Stored attachment metadata, independent of the pill's presentation.
    pub byte_count: u64,
    /// Measured once while laying out the message; paint and hit testing share it.
    pub chip_width: f32,
}

impl PartialEq for Tile {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
            && self.kind == other.kind
            && self.source == other.source
            && self.reference_path == other.reference_path
            && self.size == other.size
            && self.name == other.name
            && self.byte_count == other.byte_count
    }
}

/// A sent file the host should preview in this window. The source path is
/// present only for a byte-free local reference; copied files come from AI.
/// `owned` is true for Bot-owned conversations whose attachments require a
/// first-party `bots.manage` connection to read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttachmentOpenRequest {
    pub chat: ChatId,
    pub id: ChatAttachmentId,
    pub name: String,
    pub reference_path: Option<PathBuf>,
    pub preview: AttachmentPreview,
    pub owned: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttachmentPreview {
    Text,
    Unsupported,
}

impl AttachmentOpenRequest {
    pub(crate) fn local_file(chat: ChatId, path: PathBuf) -> Self {
        let name = path.file_name().map_or_else(
            || path.to_string_lossy().into_owned(),
            |name| name.to_string_lossy().into_owned(),
        );
        let preview = match allowed_type(&name).map(|allowed| allowed.family) {
            Some(AttachmentFamily::Text | AttachmentFamily::SourceCode) => AttachmentPreview::Text,
            _ => AttachmentPreview::Unsupported,
        };
        Self {
            chat,
            id: ChatAttachmentId::new(),
            name,
            reference_path: Some(path),
            preview,
            owned: false,
        }
    }

    fn from_tile(chat: ChatId, tile: &Tile, owned: bool) -> Self {
        let preview = match allowed_type(&tile.name).map(|allowed| allowed.family) {
            Some(AttachmentFamily::Text | AttachmentFamily::SourceCode) => AttachmentPreview::Text,
            _ => AttachmentPreview::Unsupported,
        };
        Self {
            chat,
            id: tile.id,
            name: tile.name.clone(),
            reference_path: tile.reference_path.as_deref().map(PathBuf::from),
            preview,
            owned,
        }
    }
}

impl Tile {
    pub(crate) fn of(attachment: &ChatAttachment) -> Self {
        Self {
            id: attachment.id,
            kind: attachment.kind,
            source: attachment.source,
            reference_path: attachment.reference_path.clone(),
            size: attachment.dimensions,
            name: attachment.file_name.clone(),
            byte_count: attachment.byte_count,
            chip_width: 0.0,
        }
    }

    pub(crate) fn is_image_preview(&self) -> bool {
        self.kind == AttachmentKind::Image
    }

    fn chip_label(&self) -> std::borrow::Cow<'_, str> {
        chip_label(&self.name, self.kind)
    }

    fn chip_icon(&self) -> char {
        match self.kind {
            AttachmentKind::Image => icons::IMAGE,
            AttachmentKind::Folder => icons::FOLDER,
            AttachmentKind::File => koru_ui::file_icon::glyph(None, Some(&self.name)),
        }
    }

    pub(crate) fn measure_chip(&mut self, engine: &mut TextEngine, max_w: f32) {
        let label = self.chip_label();
        self.chip_width = LabelChip::new(&label)
            .size(Size::Regular)
            .lead(Lead::Glyph(self.chip_icon()))
            .width(engine)
            .min(crate::composer_band::MAX_CHIP_W)
            .min(max_w.max(1.0));
    }
}

/// Remove-button hit target on the top-right corner of a composer image thumbnail.
pub(crate) fn image_remove_rect(rect: Rect) -> Rect {
    Rect::new(
        rect.x + rect.w - COMPOSER_IMAGE_REMOVE - 3.0,
        rect.y + 3.0,
        COMPOSER_IMAGE_REMOVE,
        COMPOSER_IMAGE_REMOVE,
    )
}

fn fit_image_box(
    size: Option<(u32, u32)>,
    max_w: f32,
    max_h: f32,
    display_scale: f32,
) -> (f32, f32) {
    let max_w = max_w.max(1.0);
    let max_h = max_h.max(1.0);
    let scale = if display_scale.is_finite() && display_scale > 1.0 {
        display_scale
    } else {
        1.0
    };
    let Some((w, h)) = size.filter(|&(w, h)| w > 0 && h > 0) else {
        let aspect = 260.0_f32 / 162.0;
        let mut w = max_w.min(260.0);
        let mut h = w / aspect;
        if h > max_h {
            h = max_h;
            w = h * aspect;
        }
        return (w.round().max(1.0), h.round().max(1.0));
    };
    // Size from natural pixels divided by OS display scale so small and
    // medium pasted images land at 1:1 physical pixels instead of enlarging
    // and displaying pixelated.
    let nat_w = (w as f32 / scale).max(1.0);
    let nat_h = (h as f32 / scale).max(1.0);
    let fit = (max_w / nat_w).min(max_h / nat_h).min(1.0);
    let dw = (nat_w * fit).max(1.0);
    let dh = (nat_h * fit).max(1.0);
    let min_w = SENT_IMAGE_MIN_HIT.min(max_w);
    let min_h = SENT_IMAGE_MIN_HIT.min(max_h);
    (dw.max(min_w).round(), dh.max(min_h).round())
}

/// Visual image previews of a sent message, laid out above the user's text
/// bubble. Returns `(rect_in_band, attachment_index)` pairs and total height.
/// When `align_right` is true, each row sits flush-right against `max_w`.
pub(crate) fn sent_image_tiles(
    tiles: &[Tile],
    max_w: f32,
    align_right: bool,
    display_scale: f32,
) -> (Vec<(Rect, usize)>, f32) {
    let images: Vec<(usize, &Tile)> = tiles
        .iter()
        .enumerate()
        .filter(|(_, tile)| tile.is_image_preview())
        .collect();
    if images.is_empty() {
        return (Vec::new(), 0.0);
    }
    let max_w = max_w.max(1.0);
    if images.len() == 1 {
        let (idx, tile) = images[0];
        let (w, h) = fit_image_box(
            tile.size,
            max_w.min(SENT_IMAGE_MAX_W),
            SENT_IMAGE_MAX_H,
            display_scale,
        );
        let x = if align_right {
            (max_w - w).max(0.0)
        } else {
            0.0
        };
        return (vec![(Rect::new(x, 0.0, w, h), idx)], h);
    }
    let cell_max_w = max_w.min(MULTI_IMAGE_MAX_W);
    let mut out: Vec<(Rect, usize)> = Vec::with_capacity(images.len());
    let mut row_start = 0usize;
    let (mut x, mut y, mut row_h) = (0.0_f32, 0.0_f32, 0.0_f32);
    let finish_row = |out: &mut [(Rect, usize)], start: usize, row_w: f32, row_h: f32| {
        let shift_x = if align_right {
            (max_w - row_w).max(0.0)
        } else {
            0.0
        };
        for (rect, _) in &mut out[start..] {
            rect.x += shift_x;
            rect.y += (row_h - rect.h) * 0.5;
        }
    };
    for (idx, tile) in images {
        let (w, h) = fit_image_box(tile.size, cell_max_w, MULTI_IMAGE_MAX_H, display_scale);
        if x > 0.0 && x + w > max_w {
            finish_row(&mut out, row_start, x - TILE_GAP, row_h);
            x = 0.0;
            y += row_h + TILE_GAP;
            row_h = 0.0;
            row_start = out.len();
        }
        out.push((Rect::new(x, y, w, h), idx));
        row_h = row_h.max(h);
        x += w + TILE_GAP;
    }
    finish_row(&mut out, row_start, (x - TILE_GAP).max(0.0), row_h);
    (out, y + row_h)
}

/// Non-image attachment pills (files and folders) wrapped into rows inside the
/// message bubble.
pub(crate) fn non_image_tiles(tiles: &[Tile], max_w: f32) -> (Vec<(Rect, usize)>, f32) {
    let mut rects = Vec::new();
    let (mut x, mut y) = (0.0_f32, 0.0_f32);
    let height = Size::Regular.height();
    for (idx, tile) in tiles.iter().enumerate() {
        if tile.is_image_preview() {
            continue;
        }
        let w = tile.chip_width.max(1.0).min(max_w.max(1.0));
        if x > 0.0 && x + w > max_w {
            x = 0.0;
            y += height + TILE_GAP;
        }
        rects.push((Rect::new(x, y, w, height), idx));
        x += w + TILE_GAP;
    }
    let total_height = if rects.is_empty() { 0.0 } else { y + height };
    (rects, total_height)
}

/// The pills of a sent message, wrapped into rows no wider than `max_w`.
pub(crate) fn card_tiles(tiles: &[Tile], max_w: f32) -> (Vec<Rect>, f32) {
    let mut rects = Vec::with_capacity(tiles.len());
    let (mut x, mut y) = (0.0_f32, 0.0_f32);
    let height = Size::Regular.height();
    for tile in tiles {
        let w = tile.chip_width.max(1.0).min(max_w.max(1.0));
        if x > 0.0 && x + w > max_w {
            x = 0.0;
            y += height + TILE_GAP;
        }
        rects.push(Rect::new(x, y, w, height));
        x += w + TILE_GAP;
    }
    let total_height = if tiles.is_empty() { 0.0 } else { y + height };
    (rects, total_height)
}

fn chip_label(name: &str, kind: AttachmentKind) -> std::borrow::Cow<'_, str> {
    let (stem, extension) = if kind == AttachmentKind::Folder {
        (name, "")
    } else {
        name.rsplit_once('.')
            .filter(|(stem, extension)| !stem.is_empty() && !extension.is_empty())
            .map_or((name, ""), |(stem, _)| (stem, &name[stem.len()..]))
    };
    let length = stem.chars().count();
    if length <= 13 {
        return std::borrow::Cow::Borrowed(name);
    }
    let start: String = stem.chars().take(6).collect();
    let end: String = stem.chars().skip(length - 6).collect();
    std::borrow::Cow::Owned(format!("{start}…{end}{extension}"))
}

/// A copied file the upload thread could not read: gone, locked, or a
/// cloud placeholder that would not download. The window's own code, never
/// the service's.
const UNREADABLE: &str = "attachment_unreadable";

/// The one line a refused or failed store shows, by the service's code.
pub(crate) fn failure_line(failure: &Failure, lang: Lang) -> (String, bool) {
    let key = match failure.code.as_str() {
        attachment_codes::TOO_LARGE => Key::AiAttachmentTooLarge,
        attachment_codes::LIMIT => Key::AiAttachmentLimit,
        attachment_codes::TYPE_NOT_ALLOWED => Key::AiAttachmentMismatch,
        attachment_codes::STORAGE => Key::AiAttachmentDiskFull,
        attachment_codes::MISSING => Key::AiAttachmentMissing,
        attachment_codes::UNSUPPORTED => Key::AiAttachmentsAgentsOnly,
        UNREADABLE => Key::AiAttachmentUnreadable,
        "ai_unavailable" | "gateway_unavailable" | "ai_worker_saturated" | "ai_worker_timeout" => {
            Key::AiAttachmentServiceDown
        }
        _ => Key::AiAttachmentFailed,
    };
    (koru_i18n::t(lang, key).to_owned(), failure.retryable)
}

/// A thumbnail in the surface's cache, keyed by attachment id — the same
/// key before and after the send, so a sent card shows the strip's picture
/// without fetching it again.
pub(crate) enum Thumb {
    /// Asked for once; not asked again while it is on its way.
    Pending,
    Ready(LoadedImage),
    /// Could not be read or decoded; asked again after [`THUMB_RETRY`].
    Failed(Instant),
}

/// The thumbnails a window keeps: decoded brushes up to [`THUMB_CACHE_BYTES`],
/// the least recently visible going first. An evicted picture is fetched
/// again when its attachment is next on screen.
#[derive(Default)]
pub(crate) struct ThumbCache {
    entries: HashMap<ChatAttachmentId, (Thumb, u64)>,
    bytes: usize,
    tick: u64,
}

impl ThumbCache {
    /// A visible thumbnail, marked as just used for eviction.
    pub(crate) fn get(&mut self, id: ChatAttachmentId) -> Option<&Thumb> {
        self.tick += 1;
        let tick = self.tick;
        let (thumb, used) = self.entries.get_mut(&id)?;
        *used = tick;
        Some(thumb)
    }

    /// Whether a tile on screen should ask for its thumbnail: never asked,
    /// or failed long enough ago to try again.
    pub(crate) fn wants(&self, id: ChatAttachmentId, now: Instant) -> bool {
        match self.entries.get(&id) {
            None => true,
            Some((Thumb::Failed(at), _)) => now.duration_since(*at) >= THUMB_RETRY,
            Some(_) => false,
        }
    }

    pub(crate) fn pending(&mut self, id: ChatAttachmentId) {
        self.put(id, Thumb::Pending);
    }

    pub(crate) fn failed(&mut self, id: ChatAttachmentId, now: Instant) {
        self.put(id, Thumb::Failed(now));
    }

    pub(crate) fn ready(&mut self, id: ChatAttachmentId, image: LoadedImage) {
        self.put(id, Thumb::Ready(image));
        while self.bytes > THUMB_CACHE_BYTES {
            let oldest = self
                .entries
                .iter()
                .filter(|(other, (thumb, _))| **other != id && matches!(thumb, Thumb::Ready(_)))
                .min_by_key(|(_, (_, used))| *used)
                .map(|(other, _)| *other);
            let Some(oldest) = oldest else {
                break;
            };
            self.remove(oldest);
        }
    }

    pub(crate) fn remove(&mut self, id: ChatAttachmentId) {
        if let Some((thumb, _)) = self.entries.remove(&id) {
            self.bytes = self.bytes.saturating_sub(weight(&thumb));
        }
    }

    pub(crate) fn any_pending(&self) -> bool {
        self.entries
            .values()
            .any(|(thumb, _)| matches!(thumb, Thumb::Pending))
    }

    #[cfg(test)]
    pub(crate) fn bytes(&self) -> usize {
        self.bytes
    }

    fn put(&mut self, id: ChatAttachmentId, thumb: Thumb) {
        self.remove(id);
        self.tick += 1;
        self.bytes += weight(&thumb);
        self.entries.insert(id, (thumb, self.tick));
    }
}

fn weight(thumb: &Thumb) -> usize {
    match thumb {
        Thumb::Ready(image) => image.width as usize * image.height as usize * 4,
        Thumb::Pending | Thumb::Failed(_) => 0,
    }
}

/// Answers from the threads, drained on the surface's maintenance tick.
pub(crate) enum Event {
    Clipboard(Result<koru_clipboard::AttachmentPayload, koru_clipboard::Error>),
    Stored {
        chat: ChatId,
        id: ChatAttachmentId,
        result: Result<ChatAttachment, Failure>,
    },
    /// A thumbnail decoded, or not: fetched for a sent picture, or a
    /// draft's own bytes.
    Decoded {
        id: ChatAttachmentId,
        image: Option<LoadedImage>,
    },
    /// A picture for the viewer, decoded with its mips, and the original's
    /// bytes for *Open in external app*; `None` when it could not be read or
    /// decoded.
    ViewerReady {
        chat: ChatId,
        id: ChatAttachmentId,
        picture: Option<(Arc<ViewerImage>, bytes::Bytes)>,
    },
    /// A copy was handed to the system's app; or the line that says why it
    /// could not be.
    Opened {
        failed: Option<Key>,
    },
}

/// What an upload stores: bytes already here, or a copied file read on the
/// upload thread.
enum Payload {
    Bytes(bytes::Bytes),
    Path(PathBuf),
}

enum Upload {
    Put {
        chat: ChatId,
        id: ChatAttachmentId,
        file_name: String,
        source: AttachmentSource,
        payload: Payload,
    },
    Reference {
        chat: ChatId,
        id: ChatAttachmentId,
        kind: AttachmentKind,
        path: String,
    },
    Remove {
        chat: ChatId,
        id: ChatAttachmentId,
    },
}

enum ThumbJob {
    /// A draft's own bytes, already here.
    Decode(ChatAttachmentId, bytes::Bytes),
    /// A sent picture's thumbnail, from the service.
    Fetch(ChatId, ChatAttachmentId),
    /// A picture for the viewer: its own bytes when they are here (a draft
    /// still being stored), else the original from the service.
    Viewer(
        ChatId,
        ChatAttachmentId,
        Option<bytes::Bytes>,
        Option<PathBuf>,
    ),
}

/// The threads behind the strip and the tiles, started on first use. None
/// of them shares the reader's queue, so a screen of thumbnails can never
/// keep a person's own command out of it.
pub(crate) struct Work {
    root: Option<PathBuf>,
    /// How its threads connect: an owned surface's attachments belong to a
    /// conversation only `bots.manage` can reach (Bots P1.8 S3).
    scopes: super::reader::Scopes,
    events_tx: Sender<Event>,
    events: Receiver<Event>,
    uploads: Option<Sender<Upload>>,
    thumbs: Option<Sender<ThumbJob>>,
    /// Jobs handed out and not yet answered: while any is, the surface
    /// keeps a maintenance deadline.
    in_flight: usize,
    /// The thumbnails a test asked for, which it answers itself.
    #[cfg(test)]
    pub(crate) fetched: Vec<ChatAttachmentId>,
    /// The pictures a test asked the viewer for, and the copies it asked to
    /// open, which it answers itself.
    #[cfg(test)]
    pub(crate) viewer_fetched: Vec<ChatAttachmentId>,
    #[cfg(test)]
    pub(crate) viewer_paths: Vec<Option<PathBuf>>,
    #[cfg(test)]
    pub(crate) opened: Vec<(ChatAttachmentId, String, koru_window::OpenAs)>,
    /// The viewer's pictures a test asked to copy, by their natural size.
    #[cfg(test)]
    pub(crate) copied: Vec<(u32, u32)>,
}

impl Work {
    pub(crate) fn new(root: Option<PathBuf>) -> Self {
        let (events_tx, events) = channel();
        Self {
            root,
            scopes: super::reader::Scopes::Ordinary,
            events_tx,
            events,
            uploads: None,
            thumbs: None,
            in_flight: 0,
            #[cfg(test)]
            fetched: Vec::new(),
            #[cfg(test)]
            viewer_fetched: Vec::new(),
            #[cfg(test)]
            viewer_paths: Vec::new(),
            #[cfg(test)]
            opened: Vec::new(),
            #[cfg(test)]
            copied: Vec::new(),
        }
    }

    /// The same work, connecting as `scopes` says. Before any thread has
    /// started: a thread keeps the connection it was born with.
    pub(crate) fn with_scopes(mut self, scopes: super::reader::Scopes) -> Self {
        self.scopes = scopes;
        self
    }

    pub(crate) fn busy(&self) -> bool {
        self.in_flight > 0
    }

    /// Read the clipboard's picture or files on `koru-clipboard`'s worker.
    /// Never in a test: the suite must not touch the desktop clipboard.
    pub(crate) fn read_clipboard(&mut self) -> bool {
        if cfg!(any(test, feature = "no-client")) {
            return false;
        }
        let events = self.events_tx.clone();
        let spawned = koru_clipboard::spawn_attachment_read(
            koru_clipboard::ImageLimits::default(),
            move |result| {
                let _ = events.send(Event::Clipboard(result));
            },
        );
        if spawned.is_ok() {
            self.in_flight += 1;
        }
        spawned.is_ok()
    }

    /// Store a draft with the AI service, on the upload thread: its bytes,
    /// or the copied file they are read from there.
    pub(crate) fn put(&mut self, chat: ChatId, draft: &Draft) {
        if let Some(path) = &draft.reference_path {
            self.upload(Upload::Reference {
                chat,
                id: draft.id,
                kind: draft.kind,
                path: path.clone(),
            });
            return;
        }
        let payload = match (&draft.bytes, &draft.path) {
            (Some(bytes), _) => Payload::Bytes(bytes.clone()),
            (None, Some(path)) => Payload::Path(path.clone()),
            (None, None) => return,
        };
        self.upload(Upload::Put {
            chat,
            id: draft.id,
            file_name: draft.file_name.clone(),
            source: draft.source,
            payload,
        });
    }

    /// Remove a staged attachment the person took out of the strip. Queued
    /// behind its own upload, so it goes after it whatever that answered —
    /// a timed-out upload may still have been stored.
    pub(crate) fn remove(&mut self, chat: ChatId, id: ChatAttachmentId) {
        self.upload(Upload::Remove { chat, id });
    }

    fn upload(&mut self, job: Upload) {
        // A test, or a host built without a client, dials nothing: the job
        // goes nowhere and its answer is the test's to hand in.
        if cfg!(any(test, feature = "no-client")) {
            return;
        }
        let put = match &job {
            Upload::Put { chat, id, .. } | Upload::Reference { chat, id, .. } => Some((*chat, *id)),
            Upload::Remove { .. } => None,
        };
        let (root, scopes, events) = (self.root.clone(), self.scopes, self.events_tx.clone());
        let sender = self
            .uploads
            .get_or_insert_with(|| spawn_uploader(root, scopes, events));
        // Unbounded: a strip holds at most ten drafts, and a removal must
        // never be dropped for want of room.
        let sent = sender.send(job).is_ok();
        if let Some((chat, id)) = put {
            self.in_flight += 1;
            if !sent {
                // Answered at once, through the same door, so the tile turns
                // red rather than spinning.
                let _ = self.events_tx.send(Event::Stored {
                    chat,
                    id,
                    result: Err(unavailable()),
                });
            }
        }
    }

    /// Decode a draft's own bytes on `koru-ai-thumbs`; the bytes are shared,
    /// never copied.
    pub(crate) fn decode(&mut self, id: ChatAttachmentId, bytes: bytes::Bytes) {
        self.thumb(ThumbJob::Decode(id, bytes));
    }

    /// Fetch and decode a sent picture's thumbnail on `koru-ai-thumbs`, on
    /// a client of its own.
    pub(crate) fn fetch_thumbnail(&mut self, chat: ChatId, id: ChatAttachmentId) {
        let job = ThumbJob::Fetch(chat, id);
        // A test answers its own fetches; nothing is dialed.
        #[cfg(test)]
        if let ThumbJob::Fetch(_, id) = job {
            self.fetched.push(id);
        }
        #[cfg(not(test))]
        self.thumb(job);
    }

    /// Fetch, decode and build the mips of a picture for the viewer, on
    /// `koru-ai-thumbs`; a draft's own bytes are shared, never copied.
    pub(crate) fn open_viewer(
        &mut self,
        chat: ChatId,
        id: ChatAttachmentId,
        bytes: Option<bytes::Bytes>,
        path: Option<PathBuf>,
    ) {
        let job = ThumbJob::Viewer(chat, id, bytes, path);
        // A test answers its own; nothing is dialed or decoded.
        #[cfg(test)]
        if let ThumbJob::Viewer(_, id, _, path) = &job {
            self.viewer_fetched.push(*id);
            self.viewer_paths.push(path.clone());
        }
        // A host built without a client dials nothing for the original.
        #[cfg(not(test))]
        if !(cfg!(feature = "no-client") && matches!(job, ThumbJob::Viewer(_, _, None, None))) {
            self.thumb(job);
        }
    }

    /// Put the viewer's picture on the system clipboard, from a helper
    /// thread. A test records it instead: the suite must not touch the
    /// desktop clipboard.
    pub(crate) fn copy_picture(&mut self, image: Arc<ViewerImage>) {
        #[cfg(test)]
        self.copied.push(image.natural_size());
        #[cfg(not(test))]
        ViewerImage::copy_to_clipboard(image);
    }

    /// Open a picture's bytes in the system's app, from a temporary copy
    /// written on a helper thread (`koru_window::open_bytes_as_file`).
    pub(crate) fn open_externally(
        &mut self,
        id: ChatAttachmentId,
        file_name: &str,
        bytes: bytes::Bytes,
    ) {
        #[cfg(test)]
        {
            let _ = bytes;
            self.opened
                .push((id, file_name.to_owned(), koru_window::OpenAs::AsIs));
        }
        #[cfg(not(test))]
        {
            if cfg!(feature = "no-client") {
                return;
            }
            let events = self.events_tx.clone();
            let name = file_name.to_owned();
            let spawned = std::thread::Builder::new()
                .name("koru-ai-open".into())
                .spawn(move || {
                    let result = koru_window::open_bytes_as_file(
                        &id.to_string(),
                        &name,
                        &bytes,
                        koru_window::OpenAs::AsIs,
                    );
                    let _ = events.send(Event::Opened {
                        failed: opened_failure(&result),
                    });
                });
            if spawned.is_ok() {
                self.in_flight += 1;
            }
        }
    }

    /// Open a stored file in the system's app: fetched from the service and
    /// written as a temporary copy on a helper thread — a text or
    /// source-code file as `<name>.txt` (D12).
    pub(crate) fn open_file(&mut self, chat: ChatId, id: ChatAttachmentId, file_name: &str) {
        let how = open_as(file_name);
        #[cfg(test)]
        {
            let _ = chat;
            self.opened.push((id, file_name.to_owned(), how));
        }
        #[cfg(not(test))]
        {
            if cfg!(feature = "no-client") {
                return;
            }
            let (root, scopes, events) = (self.root.clone(), self.scopes, self.events_tx.clone());
            let name = file_name.to_owned();
            let spawned = std::thread::Builder::new()
                .name("koru-ai-open".into())
                .spawn(move || {
                    let bytes = scopes
                        .connect(root.as_deref())
                        .ok()
                        .and_then(|client| client.ai().attachment_bytes(chat, id).ok());
                    let failed = match bytes {
                        None => Some(Key::AiAttachmentMissing),
                        Some(bytes) => opened_failure(&koru_window::open_bytes_as_file(
                            &id.to_string(),
                            &name,
                            &bytes,
                            how,
                        )),
                    };
                    let _ = events.send(Event::Opened { failed });
                });
            if spawned.is_ok() {
                self.in_flight += 1;
            }
        }
    }

    fn thumb(&mut self, job: ThumbJob) {
        let (root, scopes, events) = (self.root.clone(), self.scopes, self.events_tx.clone());
        let sender = self
            .thumbs
            .get_or_insert_with(|| spawn_thumbnailer(root, scopes, events));
        if sender.send(job).is_ok() {
            self.in_flight += 1;
        }
    }

    pub(crate) fn try_event(&mut self) -> Option<Event> {
        let event = self.events.try_recv().ok()?;
        self.in_flight = self.in_flight.saturating_sub(1);
        Some(event)
    }

    /// Hand an answer in as the threads would, for a test.
    #[cfg(test)]
    pub(crate) fn inject(&mut self, event: Event) {
        self.in_flight += 1;
        let _ = self.events_tx.send(event);
    }
}

/// The line for a copy the system would not open, logged without its name.
#[cfg(not(test))]
fn opened_failure(result: &std::io::Result<PathBuf>) -> Option<Key> {
    let error = result.as_ref().err()?;
    tracing::debug!(
        target: "koru_ai_ui::attachments",
        kind = ?error.kind(),
        "an attachment could not be opened in another app"
    );
    Some(Key::AiOpenNoApp)
}

fn unavailable() -> Failure {
    Failure {
        code: "ai_unavailable".into(),
        message: "The AI service is not available.".into(),
        retryable: true,
        details: Default::default(),
    }
}

/// `koru-ai-upload`: one job at a time on a client of its own; a store
/// answers that the service is not available when no client connects.
fn spawn_uploader(
    root: Option<PathBuf>,
    scopes: super::reader::Scopes,
    events: Sender<Event>,
) -> Sender<Upload> {
    let (sender, jobs) = channel::<Upload>();
    let spawned = std::thread::Builder::new()
        .name("koru-ai-upload".into())
        .spawn(move || {
            let mut client = None;
            while let Ok(job) = jobs.recv() {
                if client.is_none() {
                    client = scopes.connect(root.as_deref()).ok();
                }
                match job {
                    Upload::Put {
                        chat,
                        id,
                        file_name,
                        source,
                        payload,
                    } => {
                        let started = std::time::Instant::now();
                        let result = read_payload(payload).and_then(|bytes| match &client {
                            Some(client) => client
                                .ai()
                                .put_attachment(chat, id, &file_name, source, bytes)
                                .map(|response| response.attachment),
                            None => Err(unavailable()),
                        });
                        let byte_count = result
                            .as_ref()
                            .map_or(0, |attachment| attachment.byte_count);
                        tracing::debug!(
                            target: "koru_ai_ui::attachments",
                            attachment_id = %id,
                            byte_count,
                            outcome = if result.is_ok() { "stored" } else { "failed" },
                            upload_ms = started.elapsed().as_secs_f64() * 1_000.0,
                            "attachment upload finished"
                        );
                        if events.send(Event::Stored { chat, id, result }).is_err() {
                            return;
                        }
                    }
                    Upload::Reference {
                        chat,
                        id,
                        kind,
                        path,
                    } => {
                        let result = match &client {
                            Some(client) => client
                                .ai()
                                .reference_attachment(
                                    chat,
                                    koru_ai_wire::ReferenceAttachmentRequest { id, kind, path },
                                )
                                .map(|response| response.attachment),
                            None => Err(unavailable()),
                        };
                        if events.send(Event::Stored { chat, id, result }).is_err() {
                            return;
                        }
                    }
                    Upload::Remove { chat, id } => {
                        if let Some(client) = &client
                            && let Err(failure) = client.ai().remove_attachment(chat, id)
                        {
                            tracing::debug!(
                                target: "koru_ai_ui::attachments",
                                code = failure.code,
                                "a staged attachment was not removed; the service's sweep will"
                            );
                        }
                    }
                }
            }
        });
    if spawned.is_err() {
        tracing::warn!(target: "koru_ai_ui::attachments", "the attachment upload thread did not start");
    }
    sender
}

/// A copied file's bytes, its size checked before a byte is read: one over
/// the limit is refused without reading it (D7), one that cannot be read is
/// said to be unreadable.
fn read_payload(payload: Payload) -> Result<bytes::Bytes, Failure> {
    let path = match payload {
        Payload::Bytes(bytes) => return Ok(bytes),
        Payload::Path(path) => path,
    };
    let unreadable = || Failure {
        code: UNREADABLE.into(),
        message: "The file could not be read.".into(),
        retryable: true,
        details: Default::default(),
    };
    let metadata = std::fs::metadata(&path).map_err(|_| unreadable())?;
    if !metadata.is_file() {
        return Err(unreadable());
    }
    if metadata.len() > koru_ai_core::attachments::MAX_ATTACHMENT_BYTES {
        return Err(Failure {
            code: attachment_codes::TOO_LARGE.into(),
            message: "The attachment is larger than the limit.".into(),
            retryable: false,
            details: Default::default(),
        });
    }
    std::fs::read(&path)
        .map(bytes::Bytes::from)
        .map_err(|_| unreadable())
}

/// `koru-ai-thumbs`: fetch a sent picture's thumbnail on a client of its
/// own, or take a draft's bytes, and decode either to a brush no larger
/// than [`THUMB_EDGE`] — never on the window thread, never through the
/// reader's queue.
fn spawn_thumbnailer(
    root: Option<PathBuf>,
    scopes: super::reader::Scopes,
    events: Sender<Event>,
) -> Sender<ThumbJob> {
    let (sender, jobs) = channel::<ThumbJob>();
    let spawned = std::thread::Builder::new()
        .name("koru-ai-thumbs".into())
        .spawn(move || {
            let mut client = None;
            while let Ok(job) = jobs.recv() {
                let started = std::time::Instant::now();
                let (id, bytes) = match job {
                    ThumbJob::Viewer(chat, id, bytes, path) => {
                        let bytes = match (bytes, path) {
                            (Some(bytes), _) => Some(bytes),
                            (None, Some(path)) => read_payload(Payload::Path(path)).ok(),
                            (None, None) => {
                                if client.is_none() {
                                    client = scopes.connect(root.as_deref()).ok();
                                }
                                client
                                    .as_ref()
                                    .and_then(|client| client.ai().attachment_bytes(chat, id).ok())
                                    .map(bytes::Bytes::from)
                            }
                        };
                        let picture = bytes.and_then(|bytes| {
                            ViewerImage::decode(&bytes, viewer_limits())
                                .map(|image| (Arc::new(image), bytes))
                        });
                        tracing::debug!(
                            target: "koru_ai_ui::attachments",
                            attachment_id = %id,
                            decoded = picture.is_some(),
                            viewer_ms = started.elapsed().as_secs_f64() * 1_000.0,
                            "attachment ready for the viewer"
                        );
                        if events
                            .send(Event::ViewerReady { chat, id, picture })
                            .is_err()
                        {
                            return;
                        }
                        continue;
                    }
                    ThumbJob::Decode(id, bytes) => (id, Some(bytes)),
                    ThumbJob::Fetch(chat, id) => {
                        if client.is_none() {
                            client = scopes.connect(root.as_deref()).ok();
                        }
                        let bytes = client
                            .as_ref()
                            .and_then(|client| client.ai().attachment_thumbnail(chat, id).ok())
                            .map(bytes::Bytes::from);
                        (id, bytes)
                    }
                };
                let image = bytes.as_deref().and_then(decode_thumbnail);
                tracing::debug!(
                    target: "koru_ai_ui::attachments",
                    attachment_id = %id,
                    decoded = image.is_some(),
                    thumbnail_ms = started.elapsed().as_secs_f64() * 1_000.0,
                    "attachment thumbnail ready"
                );
                if events.send(Event::Decoded { id, image }).is_err() {
                    return;
                }
            }
        });
    if spawned.is_err() {
        tracing::warn!(target: "koru_ai_ui::attachments", "the thumbnail thread did not start");
    }
    sender
}

/// The bounds a picture is decoded within for the viewer: the service's own
/// preview limits (D7), so a decode bomb is refused here as it was there.
fn viewer_limits() -> image::Limits {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(koru_ai_core::attachments::MAX_PREVIEW_EDGE);
    limits.max_image_height = Some(koru_ai_core::attachments::MAX_PREVIEW_EDGE);
    limits.max_alloc = Some(koru_ai_core::attachments::MAX_PREVIEW_PIXELS * 4 + 64 * 1024 * 1024);
    limits
}

pub(crate) fn decode_thumbnail(bytes: &[u8]) -> Option<LoadedImage> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(koru_ai_core::attachments::MAX_PREVIEW_EDGE);
    limits.max_image_height = Some(koru_ai_core::attachments::MAX_PREVIEW_EDGE);
    limits.max_alloc = Some(koru_ai_core::attachments::MAX_PREVIEW_PIXELS * 4 + 64 * 1024 * 1024);
    reader.limits(limits);
    let decoded = reader.decode().ok()?;
    let decoded = if decoded.width().max(decoded.height()) > THUMB_EDGE {
        decoded.resize(
            THUMB_EDGE,
            THUMB_EDGE,
            image::imageops::FilterType::Lanczos3,
        )
    } else {
        decoded
    };
    let rgba = decoded.to_rgba8();
    let (width, height) = rgba.dimensions();
    let data = vello::peniko::ImageData {
        data: vello::peniko::Blob::new(Arc::new(rgba.into_raw())),
        format: vello::peniko::ImageFormat::Rgba8,
        alpha_type: vello::peniko::ImageAlphaType::Alpha,
        width,
        height,
    };
    Some(LoadedImage {
        brush: vello::peniko::ImageBrush::new(data).with_quality(vello::peniko::ImageQuality::High),
        width,
        height,
    })
}

/// Where a host lifts the chat's viewer to: the window. `origin` is where the
/// surface's own coordinates put the window's top-left — `(0, 0)` for a
/// surface laid out in window coordinates, the pane's top-left for one laid
/// out in its pane's — and `size` the window's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewerLift {
    pub origin: (f32, f32),
    pub size: (f32, f32),
}

/// A picture open in the shared viewer (R3, F3).
pub(crate) struct ChatViewer {
    pub viewer: MediaViewer,
    /// The original's bytes, kept while the viewer is up for *Open in
    /// external app*; a vector diagram has no attachment to open.
    pub attachment: Option<(ChatAttachmentId, String, bytes::Bytes)>,
}

/// The drafts of every chat, kept per chat so a draft survives a switch to
/// another chat and back (D15).
#[derive(Default)]
pub(crate) struct Strips {
    by_chat: HashMap<ChatId, Vec<Draft>>,
}

impl Strips {
    pub(crate) fn get(&self, chat: ChatId) -> &[Draft] {
        self.by_chat.get(&chat).map_or(&[], Vec::as_slice)
    }

    pub(crate) fn push(&mut self, chat: ChatId, draft: Draft) {
        self.by_chat.entry(chat).or_default().push(draft);
    }

    pub(crate) fn draft_mut(&mut self, chat: ChatId, id: ChatAttachmentId) -> Option<&mut Draft> {
        self.by_chat
            .get_mut(&chat)?
            .iter_mut()
            .find(|draft| draft.id == id)
    }

    pub(crate) fn remove(&mut self, chat: ChatId, id: ChatAttachmentId) -> Option<Draft> {
        let drafts = self.by_chat.get_mut(&chat)?;
        let index = drafts.iter().position(|draft| draft.id == id)?;
        Some(drafts.remove(index))
    }

    pub(crate) fn take(&mut self, chat: ChatId) -> Vec<Draft> {
        self.by_chat.remove(&chat).unwrap_or_default()
    }

    /// How many of a chat's drafts are still being stored.
    pub(crate) fn storing(&self, chat: ChatId) -> usize {
        self.get(chat)
            .iter()
            .filter(|draft| draft.state == DraftState::Storing)
            .count()
    }

    pub(crate) fn any_failed(&self, chat: ChatId) -> bool {
        self.get(chat)
            .iter()
            .any(|draft| matches!(draft.state, DraftState::Failed { .. }))
    }
}

// ----- the surface's side -------------------------------------------------

impl ChatSurface {
    /// The open chat's draft attachments.
    pub(super) fn strip(&self) -> &[Draft] {
        self.current_chat_id()
            .map_or(&[], |chat| self.strips.get(chat))
    }

    pub(super) fn has_strip(&self) -> bool {
        !self.strip().is_empty()
    }

    /// How much taller the composer's box is for its strip: the strip's row
    /// above the text, at the box's own top padding.
    pub(super) fn strip_band(&self) -> f32 {
        // A reply's or a forward's bar first, then the chips under it.
        let quote = self.quote_band();
        if self.chip_band.shown_height > 0.0 {
            quote + COMPOSER_PAD_TOP + self.chip_band.shown_height + crate::composer_band::GAP
        } else if quote > 0.0 {
            quote + crate::composer_band::GAP
        } else {
            0.0
        }
    }

    pub(super) fn attachment_chip_icon(&self, draft: &Draft) -> char {
        match draft.kind {
            AttachmentKind::Image => icons::IMAGE,
            AttachmentKind::Folder => icons::FOLDER,
            AttachmentKind::File => koru_ui::file_icon::glyph(None, Some(&draft.file_name)),
        }
    }

    pub(super) fn attachment_chip_state(
        &self,
        draft: &Draft,
    ) -> koru_ui::context_chip::ContextState {
        use koru_ui::context_chip::ContextState;
        match draft.state {
            DraftState::Storing => ContextState::Pending,
            DraftState::Failed { .. } => ContextState::Refused,
            DraftState::Stored => ContextState::Ready,
        }
    }

    fn chat_takes_attachments(&self) -> bool {
        self.transcript.as_ref().is_some_and(|transcript| {
            agents::is_agent_provider(&transcript.chat.current_model.provider)
        })
    }

    /// A paste found no text: read the clipboard's picture off this thread.
    /// Only a local agent's chat takes one (D8).
    pub(super) fn begin_attachment_paste(&mut self) -> bool {
        if self.transcript.is_none() {
            return false;
        }
        if !self.chat_takes_attachments() {
            self.refuse_brought();
            return true;
        }
        if self.clipboard_reading {
            return false;
        }
        // A picture is stored under its chat, so a new chat not made yet is
        // made for it — a pasted picture is the chat's first content — and
        // the paste is read once the service has it.
        if self.chat_unmade() {
            let chat = self.shown_chat_id();
            if self.make_unmade_chat() {
                self.paste_after_create = chat;
            }
            return true;
        }
        if !self.brought.is_empty() {
            for brought in std::mem::take(&mut self.brought) {
                self.attach_brought(brought);
            }
            return true;
        }
        self.clipboard_reading = self.attachment_work.read_clipboard();
        self.clipboard_reading
    }

    fn attach_brought(&mut self, brought: Brought) {
        use koru_clipboard::AttachmentPayload::{Bitmap, Files};
        match brought {
            Brought::Picture(png) => self.on_clipboard(Ok(Bitmap(png))),
            Brought::Files(paths) => self.on_clipboard(Ok(Files(paths))),
            Brought::Text(text) => {
                if let Some(chat) = self.current_chat_id() {
                    let name = self.pasted_text_name();
                    self.add_draft(chat, Draft::pasted_text(text, name));
                }
            }
            Brought::PictureFile(path) => {
                if let Some(chat) = self.current_chat_id() {
                    let mut draft = Draft::from_path(path, AttachmentSource::Clipboard);
                    draft.file_name = screenshot_name(std::time::SystemTime::now());
                    self.add_draft(chat, draft);
                }
            }
        }
    }

    /// *Pasted text*, with a number from the second in the same message on:
    /// the agent tells them apart by name.
    fn pasted_text_name(&self) -> String {
        let name = koru_i18n::t(self.lang, Key::LchPastedText);
        let taken = |file: &str| self.strip().iter().any(|draft| draft.file_name == file);
        (1..)
            .map(|n| match n {
                1 => format!("{name}.txt"),
                n => format!("{name} {n}.txt"),
            })
            .find(|file| !taken(file))
            .expect("a message holds only so many")
    }

    /// Whether a long text pasted now would stand beside the message.
    pub(super) fn takes_text_aside(&self) -> bool {
        self.chat_takes_attachments()
            && self.strip().len() < koru_ai_core::attachments::MAX_ATTACHMENTS_PER_MESSAGE
    }

    /// Answers from the clipboard, upload and thumbnail threads.
    pub(super) fn maintain_attachments(&mut self) -> bool {
        let mut changed = false;
        while let Some(event) = self.attachment_work.try_event() {
            changed = true;
            match event {
                Event::Clipboard(result) => {
                    self.clipboard_reading = false;
                    self.on_clipboard(result);
                }
                Event::Stored { chat, id, result } => self.on_stored(chat, id, result),
                Event::Decoded { id, image } => match image {
                    Some(image) => {
                        let dims = (image.width, image.height);
                        self.thumbnails.ready(id, image);
                        let mut resized = false;
                        for message in &mut self.message_layouts {
                            for tile in &mut message.attachments {
                                if tile.id == id && tile.size.is_none() {
                                    tile.size = Some(dims);
                                    resized = true;
                                }
                            }
                        }
                        if resized {
                            self.position_conversation_items();
                        }
                    }
                    None => self.thumbnails.failed(id, Instant::now()),
                },
                Event::ViewerReady { chat, id, picture } => self.on_viewer_ready(chat, id, picture),
                Event::Opened { failed } => {
                    if let Some(key) = failed {
                        self.status = Some(koru_i18n::t(self.lang, key).to_owned());
                    }
                }
            }
        }
        changed
    }

    /// While a thread owes an answer, the host keeps ticking.
    pub(super) fn attachment_deadline(&self) -> Option<Instant> {
        let waiting = self.attachment_work.busy() || self.thumbnails.any_pending();
        waiting.then(|| Instant::now() + Duration::from_millis(50))
    }

    fn on_clipboard(
        &mut self,
        result: Result<koru_clipboard::AttachmentPayload, koru_clipboard::Error>,
    ) {
        let Some(chat) = self.current_chat_id() else {
            return;
        };
        match result {
            Ok(koru_clipboard::AttachmentPayload::Bitmap(png)) => {
                tracing::debug!(target: "koru_ai_ui::attachments", payload = "bitmap", "clipboard read");
                let draft = Draft::pasted(png, std::time::SystemTime::now());
                self.add_draft(chat, draft);
            }
            Ok(koru_clipboard::AttachmentPayload::Files(paths)) => {
                let (allowed, refused) = sort_by_allowlist(paths);
                tracing::debug!(
                    target: "koru_ai_ui::attachments",
                    payload = "files",
                    allowed = allowed.len(),
                    refused = refused.len(),
                    "clipboard read"
                );
                for path in allowed {
                    self.add_draft(chat, Draft::from_path(path, AttachmentSource::Clipboard));
                }
                // Said after the drafts, so a limit one of them met does not
                // hide which types were refused.
                if let Some(line) = refused_line(&refused, self.lang) {
                    self.status = Some(line);
                }
            }
            Ok(koru_clipboard::AttachmentPayload::Empty) => {}
            Err(_) => {
                self.status = Some(koru_i18n::t(self.lang, Key::AiClipboardReadFailed).to_owned());
            }
        }
    }

    /// Add one draft, within the message's limits, and start storing it and
    /// decoding its thumbnail.
    pub(super) fn add_draft(&mut self, chat: ChatId, draft: Draft) {
        let drafts = self.strips.get(chat);
        let total: u64 = drafts.iter().map(|draft| draft.byte_count).sum();
        if draft.byte_count > koru_ai_core::attachments::MAX_ATTACHMENT_BYTES {
            self.status = Some(koru_i18n::t(self.lang, Key::AiAttachmentTooLarge).to_owned());
            return;
        }
        if drafts.len() >= koru_ai_core::attachments::MAX_ATTACHMENTS_PER_MESSAGE
            || total + draft.byte_count > koru_ai_core::attachments::MAX_MESSAGE_ATTACHMENT_BYTES
        {
            self.status = Some(koru_i18n::t(self.lang, Key::AiAttachmentLimit).to_owned());
            return;
        }
        if let Some(bytes) = &draft.bytes
            && draft.kind == AttachmentKind::Image
        {
            // Shared, not copied: the bytes are counted, never duplicated.
            self.thumbnails.pending(draft.id);
            self.attachment_work.decode(draft.id, bytes.clone());
        }
        self.attachment_work.put(chat, &draft);
        self.strips.push(chat, draft);
    }

    pub(super) fn on_stored(
        &mut self,
        chat: ChatId,
        id: ChatAttachmentId,
        result: Result<ChatAttachment, Failure>,
    ) {
        let Some(draft) = self.strips.draft_mut(chat, id) else {
            // Taken out of the strip while it was being stored: its removal
            // is already queued behind this upload.
            return;
        };
        match result {
            Ok(attachment) => {
                let from_file = draft.bytes.is_none();
                draft.state = DraftState::Stored;
                draft.bytes = None;
                draft.path = None;
                draft.size = attachment.dimensions;
                draft.kind = attachment.kind;
                draft.byte_count = attachment.byte_count;
                draft.file_name = attachment.file_name;
                draft.origin = attachment.origin;
                draft.reference_path = attachment.reference_path;
                // A copied picture had no bytes here to decode: its tile
                // shows the thumbnail the service made.
                if from_file && attachment.kind == AttachmentKind::Image {
                    self.thumbnails.pending(id);
                    self.attachment_work.fetch_thumbnail(chat, id);
                }
            }
            Err(failure) => {
                let (line, retryable) = failure_line(&failure, self.lang);
                draft.state = DraftState::Failed { retryable };
                if self.current_chat_id() == Some(chat) {
                    self.status = Some(line);
                }
            }
        }
    }

    /// Both press routes use the same chip geometry, including a scrolled or
    /// wrapped band, so the second click lands on the chip the first hit.
    fn strip_chip_at(&self, x: f32, y: f32) -> Option<(usize, Rect)> {
        let composer = self.composer_hit_rect;
        let origin_x = composer.x + COMPOSER_PAD_X;
        let origin_y = composer.y + self.quote_band() + COMPOSER_PAD_TOP;
        let available = (composer.w - COMPOSER_PAD_X * 2.0).max(1.0);
        let index = self.chip_band.hit(x, y, origin_x, origin_y, available)?;
        let rect = self.chip_band.chip_rect(index, origin_x, origin_y)?;
        Some((index, rect))
    }

    /// A press on the strip: × takes a draft out and removes its stored copy
    /// whatever its state — one whose upload timed out here may still have
    /// been stored; a red draft the service could not take for a passing
    /// reason is tried again with the same id.
    pub(super) fn strip_mouse_down(&mut self, x: f32, y: f32) -> Option<bool> {
        if let Some(handled) = self.quote_bar_mouse_down(x, y) {
            return Some(handled);
        }
        let (index, rect) = self.strip_chip_at(x, y)?;
        if index == 0 && self.context_document.is_some() {
            let (_, title) = self.context_document.as_ref()?;
            let chip = koru_ui::context_chip::ContextChip {
                label: title,
                secondary: "",
                icon: icons::DOCUMENT,
                state: koru_ui::context_chip::ContextState::Ready,
            };
            if chip.remove_rect(rect).contains(x, y) {
                self.remove_context_document();
            }
            return Some(true);
        }
        let chat = self.current_chat_id()?;
        let index = index - usize::from(self.context_document.is_some());
        let draft = &self.strips.get(chat)[index];
        let id = draft.id;
        let remove_hit = if draft.is_image_thumb() {
            image_remove_rect(rect)
        } else {
            koru_ui::context_chip::ContextChip {
                label: &draft.file_name,
                secondary: "",
                icon: self.attachment_chip_icon(draft),
                state: self.attachment_chip_state(draft),
            }
            .remove_rect(rect)
        };
        if remove_hit.contains(x, y) {
            self.strips.remove(chat, id)?;
            self.workspace_imports.remove(&id);
            self.workspace_import_documents.remove(&id);
            if self
                .pending_workspace_import_grant
                .as_ref()
                .is_some_and(|(_, request)| request.attachment == id)
            {
                self.pending_workspace_import_grant = None;
            }
            if self
                .workspace_import_request
                .as_ref()
                .is_some_and(|request| request.attachment == id)
            {
                self.workspace_import_request = None;
            }
            self.attachment_work.remove(chat, id);
            self.thumbnails.remove(id);
            return Some(true);
        }
        if matches!(draft.state, DraftState::Failed { retryable: true })
            && self.workspace_imports.contains_key(&id)
        {
            return Some(self.retry_workspace_import(chat, id));
        }
        if draft.state == (DraftState::Failed { retryable: true }) && draft.can_retry() {
            let draft = self.strips.draft_mut(chat, id)?;
            draft.state = DraftState::Storing;
            let draft = draft.clone();
            self.attachment_work.put(chat, &draft);
            return Some(true);
        }
        // Pictures and folders open on a double-click. Keep a single press on
        // a file's chip and the retry/remove controls as their own actions.
        match draft.state {
            DraftState::Failed { .. } => {}
            DraftState::Stored if draft.source == AttachmentSource::Path => {}
            DraftState::Stored if draft.kind == AttachmentKind::File => {
                let name = draft.file_name.clone();
                self.attachment_work.open_file(chat, id, &name);
            }
            DraftState::Storing | DraftState::Stored => {}
        }
        Some(true)
    }

    pub(super) fn strip_mouse_double_click(&mut self, x: f32, y: f32) -> Option<bool> {
        let (index, rect) = self.strip_chip_at(x, y)?;
        if index == 0 && self.context_document.is_some() {
            return Some(true);
        }
        let chat = self.current_chat_id()?;
        let index = index - usize::from(self.context_document.is_some());
        let draft = self.strips.get(chat).get(index)?;
        let remove_hit = if draft.is_image_thumb() {
            image_remove_rect(rect)
        } else {
            koru_ui::context_chip::ContextChip {
                label: &draft.file_name,
                secondary: "",
                icon: self.attachment_chip_icon(draft),
                state: self.attachment_chip_state(draft),
            }
            .remove_rect(rect)
        };
        if remove_hit.contains(x, y) {
            return Some(true);
        }
        match draft.double_click_target() {
            Some(StripOpen::Picture(tile, bytes, path)) => {
                // Every picture in the composer, to step through.
                let pictures: Vec<GalleryPicture> = self
                    .strips
                    .get(chat)
                    .iter()
                    .filter_map(|draft| match draft.double_click_target() {
                        Some(StripOpen::Picture(tile, bytes, path)) => Some((tile, bytes, path)),
                        _ => None,
                    })
                    .collect();
                self.set_viewer_gallery(pictures, tile.id);
                self.open_picture_with_path(chat, &tile, bytes, path);
            }
            Some(StripOpen::Folder(path)) => {
                crate::tool_output::open_path::open_on_the_desktop(path);
            }
            None => {}
        }
        Some(true)
    }

    // ----- the viewer (R3) ------------------------------------------------

    /// Open a picture tile in the viewer. A file reference with a picture
    /// extension uses its local path; copied pictures use their bytes or the
    /// service. Reading and decoding stay off this thread. The viewer opens
    /// only while the person remains on the chat they clicked in.
    pub(super) fn open_picture(
        &mut self,
        chat: ChatId,
        tile: &Tile,
        bytes: Option<bytes::Bytes>,
    ) -> bool {
        self.open_picture_with_path(chat, tile, bytes, None)
    }

    /// **A picture's path in a reply, clicked** (2026-11-25): the file opens
    /// in the same viewer a sent picture does, read and decoded off this
    /// thread. Anything that is not a picture comes back for the host.
    pub(crate) fn open_local_picture(
        &mut self,
        chat: ChatId,
        path: PathBuf,
    ) -> Result<(), PathBuf> {
        let Some(name) = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .filter(|name| picture_name(name))
        else {
            return Err(path);
        };
        let id = ChatAttachmentId::new();
        self.viewer_gallery = (Vec::new(), 0);
        self.viewer_opening = Some((chat, id, name));
        self.attachment_work.open_viewer(chat, id, None, Some(path));
        Ok(())
    }

    /// The pictures the viewer will step through, `shown` among them. One
    /// picture, or none, is no gallery.
    pub(crate) fn set_viewer_gallery(
        &mut self,
        pictures: Vec<GalleryPicture>,
        shown: ChatAttachmentId,
    ) {
        let at = pictures
            .iter()
            .position(|(tile, _, _)| tile.id == shown)
            .unwrap_or(0);
        self.viewer_gallery = if pictures.len() > 1 {
            (pictures, at)
        } else {
            (Vec::new(), 0)
        };
    }

    /// The sent message's pictures that `tile` is one of, in its order.
    fn message_pictures(&self, tile: ChatAttachmentId) -> Vec<GalleryPicture> {
        self.message_layouts
            .iter()
            .find(|message| message.attachments.iter().any(|other| other.id == tile))
            .map(|message| {
                message
                    .attachments
                    .iter()
                    .filter(|tile| {
                        tile.kind == AttachmentKind::Image
                            || (tile.kind == AttachmentKind::File && picture_name(&tile.name))
                    })
                    .map(|tile| (tile.clone(), None, None))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Step the viewer to the picture `step` away in its gallery: fetched
    /// and decoded as the first was, the one shown staying up until it is
    /// ready. `false` past either end, or with no gallery.
    fn step_viewer_gallery(&mut self, step: isize) -> bool {
        let (pictures, at) = &self.viewer_gallery;
        let Some(next) = at
            .checked_add_signed(step)
            .filter(|next| *next < pictures.len())
        else {
            return false;
        };
        let (tile, bytes, path) = pictures[next].clone();
        let Some(chat) = self.current_chat_id() else {
            return false;
        };
        self.viewer_gallery.1 = next;
        self.open_picture_with_path(chat, &tile, bytes, path)
    }

    fn open_picture_with_path(
        &mut self,
        chat: ChatId,
        tile: &Tile,
        bytes: Option<bytes::Bytes>,
        path: Option<PathBuf>,
    ) -> bool {
        if tile.kind != AttachmentKind::Image && !picture_name(&tile.name) {
            return false;
        }
        if self.viewer_opening.as_ref().map(|(_, id, _)| *id) == Some(tile.id) {
            return true;
        }
        self.viewer_opening = Some((chat, tile.id, tile.name.clone()));
        let path = path.or_else(|| tile.reference_path.as_ref().map(PathBuf::from));
        self.attachment_work.open_viewer(chat, tile.id, bytes, path);
        true
    }

    fn on_viewer_ready(
        &mut self,
        chat: ChatId,
        id: ChatAttachmentId,
        picture: Option<(Arc<ViewerImage>, bytes::Bytes)>,
    ) {
        let Some((asked_chat, asked_id, file_name)) = self.viewer_opening.take() else {
            return;
        };
        if asked_chat != chat || asked_id != id || self.current_chat_id() != Some(chat) {
            // Superseded by another click, or the person moved on.
            self.viewer_opening = (asked_id != id).then_some((asked_chat, asked_id, file_name));
            return;
        }
        let Some((image, bytes)) = picture else {
            self.status = Some(koru_i18n::t(self.lang, Key::AiViewerDecodeFailed).to_owned());
            return;
        };
        let viewport = self.viewer_viewport();
        let mut viewer = MediaViewer::open(
            Stage::Bitmap { image },
            ViewerOptions {
                actions: ActionSet::PICTURE,
                title: file_name.clone(),
            },
            viewport,
        );
        viewer.set_display_scale(self.display_scale);
        let (pictures, at) = &self.viewer_gallery;
        if pictures.get(*at).is_some_and(|(tile, _, _)| tile.id == id) {
            viewer.set_gallery(*at, pictures.len());
        }
        self.viewer = Some(ChatViewer {
            attachment: Some((id, file_name, bytes)),
            viewer,
        });
    }

    /// Whether a picture is open in the viewer.
    pub fn viewer_open(&self) -> bool {
        self.viewer.is_some()
    }

    /// **Lift the viewer to the window.** A host that lays this surface out
    /// in a pane or a column says where the window is and how big; the
    /// viewer then covers the window — its scrim over everything, the
    /// picture free to grow past the column — and draws through
    /// [`draw_lifted_viewer`](Self::draw_lifted_viewer) rather than in this
    /// surface's own `draw`. Input still arrives in the surface's
    /// coordinates and is translated here. `None` keeps the viewer inside
    /// the surface. Cheap to call every frame.
    pub fn set_viewer_lift(&mut self, lift: Option<ViewerLift>) {
        if self.viewer_lift == lift {
            return;
        }
        self.viewer_lift = lift;
        let (w, h) = self.viewer_viewport();
        if let Some(open) = &mut self.viewer {
            open.viewer.set_viewport(w, h);
        }
    }

    /// The viewer's window: the one it is lifted to, or this surface's.
    pub(super) fn viewer_viewport(&self) -> (f32, f32) {
        self.viewer_lift
            .map_or((self.viewport.w, self.viewport.h), |lift| lift.size)
    }

    /// A point in this surface's coordinates, in the viewer's.
    fn viewer_point(&self, x: f32, y: f32) -> (f32, f32) {
        match self.viewer_lift {
            Some(lift) => (x + lift.origin.0, y + lift.origin.1),
            None => (x - self.viewport.x, y - self.viewport.y),
        }
    }

    /// Paint the lifted viewer at the window's root. Nothing unless a
    /// picture is open and lifted.
    pub fn draw_lifted_viewer(&mut self, canvas: &mut Scene, root: Affine) {
        if let (Some(open), Some(_)) = (&mut self.viewer, &self.viewer_lift) {
            open.viewer.draw(canvas, root, &mut self.engine);
        }
    }

    /// Paint a viewer that is not lifted, over this surface, last.
    pub(super) fn draw_unlifted_viewer(&mut self, canvas: &mut Scene, root: Affine) {
        if let (Some(open), None) = (&mut self.viewer, &self.viewer_lift) {
            let root =
                root * Affine::translate((f64::from(self.viewport.x), f64::from(self.viewport.y)));
            open.viewer.draw(canvas, root, &mut self.engine);
        }
    }

    /// The viewer as a screen reader hears it, in the coordinates this
    /// surface is laid out in — the window's, when it is lifted.
    pub fn viewer_semantics(&self, lang: Lang) -> Option<ViewerSemantics> {
        let open = self.viewer.as_ref()?;
        let mut semantics = open.viewer.semantics(lang);
        if self.viewer_lift.is_none() {
            let (dx, dy) = (self.viewport.x, self.viewport.y);
            let shift = |rect: &mut Rect| {
                rect.x += dx;
                rect.y += dy;
            };
            shift(&mut semantics.bounds);
            shift(&mut semantics.zoom.rect);
            for button in &mut semantics.buttons {
                shift(&mut button.rect);
            }
        }
        Some(semantics)
    }

    /// A screen reader pressed one of the viewer's controls.
    pub fn viewer_act(&mut self, action: ViewerAction) -> bool {
        let Some(out) = self.viewer.as_mut().map(|open| open.viewer.act(action)) else {
            return false;
        };
        self.settle_viewer(out)
    }

    /// The display-zoom chords, claimed for the picture while it is up.
    pub fn viewer_zoom_key(&mut self, key: ZoomKey) -> bool {
        let Some(open) = &mut self.viewer else {
            return false;
        };
        open.viewer.zoom_key(key);
        true
    }

    /// `Ctrl`+wheel and a pinch, claimed for the picture while it is up.
    pub fn viewer_zoom_wheel(&mut self, delta: MouseScrollDelta, x: f32, y: f32) -> bool {
        let (x, y) = self.viewer_point(x, y);
        let Some(open) = &mut self.viewer else {
            return false;
        };
        open.viewer.zoom_wheel(delta, x, y);
        true
    }

    /// Act on what the viewer left behind. `true` always: the viewer is
    /// modal and the input was its own.
    fn settle_viewer(&mut self, outcome: ViewerOutcome) -> bool {
        match outcome {
            ViewerOutcome::Handled => {}
            ViewerOutcome::Copy => {
                let Some(open) = self.viewer.as_ref() else {
                    return true;
                };
                if let Some(image) = open.viewer.picture() {
                    self.attachment_work.copy_picture(image.clone());
                } else {
                    self.diagrams.copy = open.viewer.diagram().cloned();
                }
            }
            ViewerOutcome::SaveAs => {
                let Some(open) = self.viewer.as_ref() else {
                    return true;
                };
                // A picture saves the file as it was sent, not the
                // viewer's pixels: the same bytes *Open in external app*
                // writes.
                if let Some((_, name, bytes)) = &open.attachment {
                    self.picture_save = Some((name.clone(), bytes.clone()));
                } else {
                    self.diagrams.save = open.viewer.diagram().cloned();
                }
            }
            ViewerOutcome::OpenExternally => {
                if let Some((id, name, bytes)) = self
                    .viewer
                    .as_ref()
                    .and_then(|open| open.attachment.as_ref())
                {
                    self.attachment_work
                        .open_externally(*id, name, bytes.clone());
                }
            }
            ViewerOutcome::Previous => {
                self.step_viewer_gallery(-1);
            }
            ViewerOutcome::Next => {
                self.step_viewer_gallery(1);
            }
            ViewerOutcome::Close => {
                self.viewer = None;
                self.viewer_opening = None;
                self.viewer_gallery = (Vec::new(), 0);
            }
        }
        true
    }

    /// The viewer's share of each input, while it is up: `None` when it is
    /// down and the input is the surface's.
    pub(super) fn viewer_key(
        &mut self,
        key: &KeyPress,
        text: Option<&str>,
        mods: ModifiersState,
    ) -> Option<bool> {
        let out = self.viewer.as_mut()?.viewer.key(key, text, mods);
        Some(self.settle_viewer(out))
    }

    pub(super) fn viewer_mouse_down(&mut self, x: f32, y: f32) -> Option<bool> {
        let (x, y) = self.viewer_point(x, y);
        let out = self.viewer.as_mut()?.viewer.mouse_down(x, y);
        Some(self.settle_viewer(out))
    }

    pub(super) fn viewer_mouse_move(&mut self, x: f32, y: f32) -> Option<bool> {
        let (vx, vy) = self.viewer_point(x, y);
        let open = self.viewer.as_mut()?;
        self.pointer = (x, y);
        Some(open.viewer.mouse_move(vx, vy))
    }

    /// **A right-click while the viewer is up** is the viewer's: on the
    /// picture it opens the copy-and-save menu; anywhere else it closes one.
    /// `false` when no viewer is up, and the press is the surface's.
    pub fn viewer_context_menu(&mut self, x: f32, y: f32) -> bool {
        let (x, y) = self.viewer_point(x, y);
        let Some(open) = self.viewer.as_mut() else {
            return false;
        };
        let out = open.viewer.context_menu(&mut self.engine, x, y);
        self.settle_viewer(out)
    }

    /// The viewer's picture the person asked to save: its file name and
    /// the bytes as they were sent. The host raises its *Save as…* dialog
    /// and writes them.
    pub fn take_picture_save(&mut self) -> Option<(String, bytes::Bytes)> {
        self.picture_save.take()
    }

    pub(super) fn viewer_mouse_up(&mut self) -> Option<bool> {
        let out = self.viewer.as_mut()?.viewer.mouse_up();
        Some(self.settle_viewer(out))
    }

    pub(super) fn viewer_double_click(&mut self, x: f32, y: f32) -> Option<bool> {
        let (x, y) = self.viewer_point(x, y);
        let out = self.viewer.as_mut()?.viewer.double_click(x, y);
        Some(self.settle_viewer(out))
    }

    pub(super) fn viewer_scroll(&mut self, delta: MouseScrollDelta) -> Option<bool> {
        let open = self.viewer.as_mut()?;
        open.viewer.pan_wheel(delta, WheelAxis::AsTurned);
        Some(true)
    }

    pub(super) fn viewer_cursor(&self) -> Option<CursorIcon> {
        self.viewer.as_ref().map(|open| open.viewer.cursor())
    }

    pub(super) fn viewer_resized(&mut self) {
        let (w, h) = self.viewer_viewport();
        if self.viewer_lift.is_none()
            && let Some(open) = &mut self.viewer
        {
            open.viewer.set_viewport(w, h);
        }
    }

    /// A sent attachment's tile under `(x, y)`, from the tiles last drawn.
    pub(super) fn card_tile_at(&self, x: f32, y: f32) -> Option<Tile> {
        if !self.conversation_hit_rect.contains(x, y) {
            return None;
        }
        self.card_tile_hits
            .iter()
            .find(|(rect, _)| rect.contains(x, y))
            .map(|(_, tile)| tile.clone())
    }

    /// A sent folder pill opens the same local folder as its composer chip.
    pub(super) fn card_folder_double_click(&self, x: f32, y: f32) -> Option<bool> {
        let tile = self.card_tile_at(x, y)?;
        if tile.kind != AttachmentKind::Folder {
            return None;
        }
        if let Some(path) = tile.reference_path {
            crate::tool_output::open_path::open_on_the_desktop(PathBuf::from(path));
        }
        Some(true)
    }

    /// A click on a sent attachment asks the host to open its in-window preview.
    pub(super) fn open_tile(&mut self, chat: ChatId, tile: &Tile) -> bool {
        let picture = tile.kind == AttachmentKind::Image
            || (tile.kind == AttachmentKind::File && picture_name(&tile.name));
        if picture {
            let pictures = self.message_pictures(tile.id);
            self.set_viewer_gallery(pictures, tile.id);
        }
        match tile.kind {
            AttachmentKind::Image => self.open_picture(chat, tile, None),
            AttachmentKind::File if picture_name(&tile.name) => self.open_picture(chat, tile, None),
            AttachmentKind::File => {
                let owned = self.scopes == crate::reader::Scopes::Owned;
                self.attachment_open_request =
                    Some(AttachmentOpenRequest::from_tile(chat, tile, owned));
                true
            }
            AttachmentKind::Folder => false,
        }
    }

    pub fn take_attachment_open_request(&mut self) -> Option<AttachmentOpenRequest> {
        self.attachment_open_request.take()
    }

    /// What a send carries, or `None` when it must wait: while a draft is
    /// still being stored (*Adding 1 attachment…*), or while one could not
    /// be stored. The drafts move to the sent card as its tiles, and are
    /// kept with the sent message until the service accepts it.
    pub(super) fn take_attachments_for_send(&mut self, chat: ChatId) -> Option<Vec<Draft>> {
        if !self.attachments_ready(chat) {
            return None;
        }
        let drafts = self.strips.take(chat);
        self.pending_user_tiles = drafts.iter().map(Draft::tile).collect();
        Some(drafts)
    }

    /// What a queued message carries (`queue`): the strip's drafts, on the
    /// same terms as a send — none still being stored, none that could not
    /// be — but with no sent card to show them on yet.
    pub(super) fn take_attachments_for_queue(&mut self, chat: ChatId) -> Option<Vec<Draft>> {
        self.attachments_ready(chat).then(|| self.strips.take(chat))
    }

    /// Whether the chat's drafts can go with a message now; the status line
    /// says why not.
    fn attachments_ready(&mut self, chat: ChatId) -> bool {
        let storing = self.strips.storing(chat);
        if storing > 0 {
            self.status = Some(if storing == 1 {
                koru_i18n::t(self.lang, Key::AiAttachmentAddingOne).to_owned()
            } else {
                koru_i18n::fill(
                    koru_i18n::t(self.lang, Key::AiAttachmentsAdding),
                    &[&storing.to_string()],
                )
            });
            return false;
        }
        if self.strips.any_failed(chat) {
            self.status = Some(koru_i18n::t(self.lang, Key::AiAttachmentsRemoveFailed).to_owned());
            return false;
        }
        // Copied files' sizes are known only once stored, so the message's
        // total is checked again here; the service checks it at bind too.
        let total: u64 = self
            .strips
            .get(chat)
            .iter()
            .map(|draft| draft.byte_count)
            .sum();
        if total > koru_ai_core::attachments::MAX_MESSAGE_ATTACHMENT_BYTES {
            self.status = Some(koru_i18n::t(self.lang, Key::AiAttachmentLimit).to_owned());
            return false;
        }
        true
    }

    /// A refused send's drafts, the one the service named marked red, kept
    /// together rather than put back on the strip — for a queued message,
    /// which goes back to its queue (`queue`).
    pub(super) fn mark_refused(drafts: &mut [Draft], failure: Option<&Failure>) {
        let named = failure
            .and_then(|failure| failure.details.get("attachment_id"))
            .and_then(|value| value.as_str())
            .and_then(ChatAttachmentId::parse);
        for draft in drafts {
            if Some(draft.id) == named {
                draft.state = DraftState::Failed { retryable: false };
            }
        }
    }

    /// Remove a queued message's drafts from the service, as a strip's are
    /// when its chat stops taking them.
    pub(super) fn discard_drafts(&mut self, chat: ChatId, drafts: Vec<Draft>) {
        for draft in drafts {
            self.attachment_work.remove(chat, draft.id);
            self.thumbnails.remove(draft.id);
        }
    }

    /// A send that did not go: its drafts go back to the strip, the one the
    /// service named red.
    pub(super) fn restore_drafts(
        &mut self,
        chat: ChatId,
        drafts: Vec<Draft>,
        failure: Option<&Failure>,
    ) {
        let named = failure
            .and_then(|failure| failure.details.get("attachment_id"))
            .and_then(|value| value.as_str())
            .and_then(ChatAttachmentId::parse);
        for mut draft in drafts {
            if Some(draft.id) == named {
                draft.state = DraftState::Failed { retryable: false };
            }
            self.strips.push(chat, draft);
        }
    }

    /// Whether a send's failure is about one of its attachments, so its line
    /// is the attachment's own.
    pub(super) fn refused_for_attachment(failure: &Failure) -> bool {
        [
            attachment_codes::TOO_LARGE,
            attachment_codes::LIMIT,
            attachment_codes::TYPE_NOT_ALLOWED,
            attachment_codes::NOT_FOUND,
            attachment_codes::MISSING,
            attachment_codes::SENT,
            attachment_codes::UNSUPPORTED,
            attachment_codes::STORAGE,
            attachment_codes::WORKSPACE_NOT_GRANTED,
            attachment_codes::WORKSPACE_FILE_UNAVAILABLE,
        ]
        .contains(&failure.code.as_str())
    }

    /// A chat whose provider is no longer a local agent takes no
    /// attachments: its drafts are removed, and the person told (D8).
    pub(super) fn drop_strip_if_not_agent(&mut self, chat: ChatId) {
        if self.chat_takes_attachments() || self.strips.get(chat).is_empty() {
            return;
        }
        for draft in self.strips.take(chat) {
            self.attachment_work.remove(chat, draft.id);
            self.thumbnails.remove(draft.id);
        }
        self.status =
            Some(koru_i18n::t(self.lang, Key::AiAttachmentsRemovedForProvider).to_owned());
    }

    /// Ask once for the thumbnails of tiles on screen that have none yet; a
    /// hidden chat, or a tile scrolled away, fetches nothing. They go on the
    /// thumbnail thread's own client, never the reader's queue, so a screen
    /// of pictures cannot keep a person's own command out of it.
    pub(super) fn request_thumbnails(&mut self, tiles: &[(Rect, Tile)]) {
        let Some(chat) = self.current_chat_id() else {
            return;
        };
        let now = Instant::now();
        for (_, tile) in tiles {
            if tile.kind != AttachmentKind::Image {
                continue;
            }
            let _ = self.thumbnails.get(tile.id);
            if self.thumbnails.wants(tile.id, now) {
                self.thumbnails.pending(tile.id);
                self.attachment_work.fetch_thumbnail(chat, tile.id);
            }
        }
    }

    /// The strip, inside the composer's box above the text.
    pub(super) fn draw_strip(&mut self, canvas: &mut Scene, root: Affine, band_parent: Rect) {
        self.draw_quote_bar(canvas, root, band_parent);
        if self.chip_band.rects.is_empty() {
            return;
        }
        let drafts = self
            .current_chat_id()
            .map_or_else(Vec::new, |chat| self.strips.get(chat).to_vec());
        let origin_x = band_parent.x + COMPOSER_PAD_X;
        let origin_y = band_parent.y + self.quote_band() + COMPOSER_PAD_TOP;
        let available = (band_parent.w - COMPOSER_PAD_X * 2.0).max(1.0);
        let band = self.chip_band.band_rect(origin_x, origin_y, available);
        let _strip = koru_draw::inspect::scope(
            "ComposerContextBand",
            "part",
            root,
            scene::rect(band.x, band.y, band.w, band.h),
            |r| {
                r.property(
                    "chips",
                    self.chip_band.rects.len() as f32,
                    "context and attachments",
                );
                r.property(
                    "max lines",
                    crate::composer_band::MAX_LINES as f32,
                    "bounded band",
                );
            },
        );
        canvas.push_clip_layer(
            vello::peniko::Fill::NonZero,
            root,
            &scene::rect(band.x, band.y, band.w, band.h),
        );
        let mut index = 0;
        if let Some((_, title)) = &self.context_document {
            if let Some(rect) = self.chip_band.chip_rect(index, origin_x, origin_y) {
                koru_ui::context_chip::ContextChip {
                    label: title,
                    secondary: "",
                    icon: icons::DOCUMENT,
                    state: koru_ui::context_chip::ContextState::Ready,
                }
                .draw(canvas, root, &mut self.engine, rect, self.pointer);
            }
            index += 1;
        }
        let now = Instant::now();
        let current_chat = self.current_chat_id();
        for draft in &drafts {
            let Some(rect) = self.chip_band.chip_rect(index, origin_x, origin_y) else {
                break;
            };
            if draft.is_image_thumb() {
                if draft.state == DraftState::Stored
                    && let Some(chat) = current_chat
                    && self.thumbnails.wants(draft.id, now)
                {
                    self.thumbnails.pending(draft.id);
                    self.attachment_work.fetch_thumbnail(chat, draft.id);
                }
                self.draw_composer_image_thumb(canvas, root, draft, rect);
            } else {
                let label = draft.chip_label();
                koru_ui::context_chip::ContextChip {
                    label: &label,
                    secondary: "",
                    icon: self.attachment_chip_icon(draft),
                    state: self.attachment_chip_state(draft),
                }
                .draw(canvas, root, &mut self.engine, rect, self.pointer);
            }
            index += 1;
        }
        canvas.pop_layer();
    }

    fn draw_composer_image_thumb(
        &mut self,
        canvas: &mut Scene,
        root: Affine,
        draft: &Draft,
        rect: Rect,
    ) {
        let p = koru_draw::theme::p();
        let hovered = rect.contains(self.pointer.0, self.pointer.1);
        let failed = matches!(draft.state, DraftState::Failed { .. });
        let storing = draft.state == DraftState::Storing;
        let shape = scene::rrect(rect.x, rect.y, rect.w, rect.h, COMPOSER_IMAGE_RADIUS);
        scene::fill(canvas, root, p.bg, &shape);
        let ready = matches!(self.thumbnails.get(draft.id), Some(Thumb::Ready(_)));
        canvas.push_clip_layer(vello::peniko::Fill::NonZero, root, &shape);
        if let Some(Thumb::Ready(image)) = self.thumbnails.get(draft.id) {
            let inset = Rect::new(
                rect.x + 2.0,
                rect.y + 2.0,
                (rect.w - 4.0).max(1.0),
                (rect.h - 4.0).max(1.0),
            );
            let capped = draft.size.is_some_and(|(w, h)| w.max(h) > THUMB_EDGE)
                || image.width.max(image.height) >= THUMB_EDGE;
            super::draw_image_preview(canvas, root, image, inset, capped);
        } else {
            let glyph = self.engine.icon_layout(icons::IMAGE, 20.0);
            scene::draw_layout(
                canvas,
                root,
                &glyph,
                rect.x + (rect.w - glyph.width()) * 0.5,
                rect.y + (rect.h - glyph.height()) * 0.5,
                Some(p.text_dim),
            );
        }
        if storing && ready {
            scene::fill(canvas, root, p.bg.with_alpha(0.35), &shape);
        }
        canvas.pop_layer();
        let border = if failed {
            koru_draw::theme::accent_tone("red").map_or(p.panel_border, |tone| tone.swatch)
        } else if hovered {
            p.text_dim
        } else {
            p.panel_border
        };
        scene::stroke(canvas, root, border, koru_draw::theme::BORDER_W, &shape);
        if hovered || failed {
            let badge = image_remove_rect(rect);
            let badge_hovered = badge.contains(self.pointer.0, self.pointer.1);
            let pill = scene::rrect(badge.x, badge.y, badge.w, badge.h, badge.h * 0.5);
            scene::fill(
                canvas,
                root,
                if badge_hovered { p.text } else { p.panel_bg },
                &pill,
            );
            scene::stroke(
                canvas,
                root,
                if badge_hovered {
                    p.text
                } else {
                    p.panel_border
                },
                koru_draw::theme::BORDER_W,
                &pill,
            );
            let cross = self.engine.icon_layout(icons::WINDOW_CLOSE, 10.0);
            scene::draw_layout(
                canvas,
                root,
                &cross,
                badge.x + (badge.w - cross.width()) * 0.5,
                badge.y + (badge.h - cross.height()) * 0.5,
                Some(if badge_hovered { p.bg } else { p.text }),
            );
        }
    }

    fn draw_sent_image_tile(&mut self, canvas: &mut Scene, root: Affine, tile: &Tile, rect: Rect) {
        let p = koru_draw::theme::p();
        let hovered = rect.contains(self.pointer.0, self.pointer.1);
        let shape = scene::rrect(rect.x, rect.y, rect.w, rect.h, SENT_IMAGE_RADIUS);
        scene::fill(canvas, root, p.bg, &shape);
        canvas.push_clip_layer(vello::peniko::Fill::NonZero, root, &shape);
        if let Some(Thumb::Ready(image)) = self.thumbnails.get(tile.id) {
            let capped = tile.size.is_some_and(|(w, h)| w.max(h) > THUMB_EDGE)
                || image.width.max(image.height) >= THUMB_EDGE;
            super::draw_image_preview(canvas, root, image, rect, capped);
        } else {
            let glyph = self.engine.icon_layout(icons::IMAGE, 24.0);
            scene::draw_layout(
                canvas,
                root,
                &glyph,
                rect.x + (rect.w - glyph.width()) * 0.5,
                rect.y + (rect.h - glyph.height()) * 0.5,
                Some(p.text_dim),
            );
        }
        if hovered {
            scene::fill(canvas, root, p.text.with_alpha(0.04), &shape);
        }
        canvas.pop_layer();
        scene::stroke(
            canvas,
            root,
            if hovered { p.text_dim } else { p.panel_border },
            koru_draw::theme::BORDER_W,
            &shape,
        );
    }

    /// Sent images draw as rounded visual previews above the user's bubble;
    /// files and folders keep the shared label chip styling without a remove lane.
    pub(super) fn draw_card_tiles(
        &mut self,
        canvas: &mut Scene,
        root: Affine,
        tiles: &[(Rect, Tile)],
    ) {
        for (rect, tile) in tiles {
            if tile.is_image_preview() {
                self.draw_sent_image_tile(canvas, root, tile, *rect);
                continue;
            }
            let label = tile.chip_label();
            LabelChip::new(&label)
                .size(Size::Regular)
                .lead(Lead::Glyph(tile.chip_icon()))
                .draw(
                    canvas,
                    root,
                    &mut self.engine,
                    *rect,
                    State {
                        hovered: rect.contains(self.pointer.0, self.pointer.1),
                        reveal: false,
                    },
                );
        }
    }
}

#[cfg(test)]
mod tests;
