// SPDX-License-Identifier: MPL-2.0

//! **The library page** (Library PLAN.final §5.3): a folder opened as a grid of
//! what it holds. One view for every folder — and, from P3, for the Library's
//! Home — so the grid a person learns once is the grid everywhere.
//!
//! A folder is an ordinary document under the manifest kind
//! [`KIND_FOLDER`](koru_core::explore::KIND_FOLDER), opened the way a canvas
//! is: `MainView::document_view` builds this view for it, and the tab persists
//! as `TabRef::Document` exactly as a page's does.
//!
//! **Host-fed.** The page never reads the manifest, the Store or a document:
//! the container hands it the folder's title, the path above it and its
//! children ([`LibraryPage::set_contents`]), and every press comes back as a
//! [`Request`] the container answers. It owns only what it draws — the cards'
//! geometry, the pointer, the keyboard's card and the scroll.
//!
//! **P2: previews.** A page's card is a miniature of its first screen, a
//! canvas's a miniature of its layout ([`miniature`]), from a store preview
//! the container fetched off the frame thread; each is laid out once per
//! revision and kept as a `Scene`. Until a preview arrives, and for a file or
//! a folder, the card wears its kind's glyph. The rows are a
//! [`CardGrid`](koru_ui::card_grid::CardGrid): only the rows in view, and an
//! overscan, are built, between two spacers that keep the scroll honest.
//!
//! **An external folder is the same page** (PLAN.final rung 6; the user,
//! 2026-12-20: "External folders should also have previews"): the folder on
//! disk an attached folder or one inside it is, its files and folders as
//! cards. The container feeds it from the folder's listing as it feeds a
//! Koru folder from the manifest; an item says where it is on disk
//! ([`Item::disk`]) and what its card may show — a text file's first lines
//! as a page's miniature, a picture as its thumbnail, anything else its icon.
//!
//! **Folders are a shelf, everything else is a card** (the user, 2026-12-21,
//! choosing option A of koru-ux.pen's *Folder page · Folder cards*): a folder
//! has no first screen to show, so a card of its own was an empty box. Its
//! tile is one line — its mark in its own color, its name, how many things
//! it holds — on the cards' own columns, above them.
//!
//! **A grid or a list, sorted** (PLAN.final §5.3, §5.5): the header's two
//! controls switch the page between cards and rows and choose its order.
//! Folders come first under every sort. The page asks
//! ([`Request::View`]); the container remembers the choice for the folder
//! and hands it back ([`LibraryPage::set_view`]), so two tabs on one folder
//! never disagree.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use koru_api_client::directory_roots::DirectoryTarget;
use koru_core::explore::{KIND_CANVAS, KIND_DOCUMENT, KIND_FILE, KIND_FOLDER};
use koru_core::schema::WorkspaceDoc;
use koru_core::{DocumentId, NodeId};
use koru_draw::geometry::Rect;
use koru_draw::pill::FolderTint;
use koru_draw::text::TextEngine;
use koru_draw::theme::{self, Space};
use koru_draw::{ImageCache, el, icons};
use koru_i18n::{Key as Label, Lang, t};
use koru_store_wire::previews::DocumentPreview;
use koru_ui::card_grid::{CardGrid, GridLayout};
use koru_ui::menu::Menu;
use koru_ui::preview_tile::PreviewTile;
use koru_ui::{Dropdown, DropdownOption};
use koru_workspace_host::View;
use koru_workspace_host::library_view::{LibraryChoice, LibraryLayout, LibrarySort};
use vello::Scene;
use vello::kurbo::Affine;
use winit::event::MouseScrollDelta;
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::CursorIcon;

pub mod miniature;
mod order;
mod parts;

use order::Step;

/// The narrowest a card is allowed to get before the grid drops a column.
const CARD_MIN_W: f32 = 168.0;
/// A card's thumbnail height: a page's first screen at card size.
const PREVIEW_H: f32 = 132.0;
/// The gap between cards, across and down: [`Space::S3`], which the rows
/// are laid out with — the grid has to count in the same step.
const CARD_GAP: f32 = 12.0;
/// Rows built beyond the screen, above and below.
const OVERSCAN_ROWS: usize = 1;
/// The page's side margin, as the column count is decided before layout; the
/// layout itself pads with [`Space::S8`], which this mirrors.
const PAGE_PAD_W: f32 = 32.0;
/// The kind glyph's box on a title card.
const GLYPH: f32 = 28.0;
/// A wheel notch, in points, for a line-based scroll delta.
const LINE_SCROLL: f32 = 40.0;
/// List rows built beyond the screen, above and below.
const LIST_OVERSCAN: usize = 6;
/// Past this age a date is said as a day rather than as how long ago.
const RELATIVE_FOR_MS: i64 = 30 * 24 * 60 * 60 * 1000;
/// The view button's two marks: the view a press switches to. The grid's
/// is every icon pack's *layout-grid*, the mark a canvas also wears.
const LIST_GLYPH: char = icons::LIST;
const GRID_GLYPH: char = icons::CANVAS;
const SORT_KEY: el::Key = el::Key::surface("library-page", "sort");
const VIEW_KEY: el::Key = el::Key::surface("library-page", "view");
const EMPTY_DOC_KEY: el::Key = el::Key::surface("library-page", "empty-create-document");
const EMPTY_FOLDER_KEY: el::Key = el::Key::surface("library-page", "empty-create-folder");
const EMPTY_MAP_KEY: el::Key = el::Key::surface("library-page", "empty-map-folder");
const EMPTY_IMPORT_KEY: el::Key = el::Key::surface("library-page", "empty-import");
/// Widest the centered empty-state drop-zone box grows on large viewports.
const EMPTY_BOX_MAX_W: f32 = 660.0;
/// Below this width, empty-state buttons stack instead of sitting in one row.
const EMPTY_STACK_W: f32 = 560.0;

/// One thing a folder holds, as the container read it from the manifest.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: DocumentId,
    pub title: String,
    /// The manifest kind token: page, canvas, file or folder.
    pub kind: &'static str,
    pub mime: Option<String>,
    /// Where the item is on disk, for an item of an external folder; `None`
    /// for everything the workspace itself holds.
    pub disk: Option<DiskItem>,
    /// A folder's own color: the one the person gave it, the fixed one of
    /// a folder kept on disk, or none. Plain for anything else.
    pub tint: FolderTint,
    /// How many things a folder holds, when the container knows without
    /// asking anything: what its tile says.
    pub count: Option<usize>,
    /// When it last changed, in milliseconds since the epoch; a Koru
    /// folder's is its newest descendant's.
    pub changed_ms: Option<i64>,
    /// When it was last opened on this device. Never a folder's, and never
    /// an item of a folder on disk.
    pub opened_ms: Option<i64>,
}

/// An item of an external folder: a file or a folder on disk. Its
/// [`Item::id`] is a presentation identity the container derives from the
/// target — never a document, and never stored.
#[derive(Clone, Debug, PartialEq)]
pub struct DiskItem {
    pub target: DirectoryTarget,
    /// A click opens it here, as it opens a page: a text file. Any other
    /// file is chosen by a click and opened, in its app, by a double-click.
    pub opens_here: bool,
    /// What its card may show beyond its icon.
    pub preview: DiskPreview,
    /// Its size on disk, as its folder's listing said: a preview is read
    /// again when this moves.
    pub bytes: u64,
    /// Its text is Markdown, so its first lines are read as such.
    pub markdown: bool,
}

/// What an external file's card may show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiskPreview {
    /// Its icon: a folder, a file Koru cannot read, one not on this device.
    Icon,
    /// Its first lines, laid out as a page's miniature.
    Text,
    /// Its picture, as a thumbnail.
    Picture,
}

/// A card's preview the container asks for by item: an external file's.
#[derive(Clone, Debug, PartialEq)]
pub struct DiskWant {
    pub id: DocumentId,
    pub target: DirectoryTarget,
    pub preview: DiskPreview,
    pub bytes: u64,
    pub markdown: bool,
}

impl Item {
    /// Whether a click opens the item where it was clicked, rather than only
    /// choosing it.
    fn opens_on_click(&self) -> bool {
        match &self.disk {
            Some(disk) => self.kind != KIND_FILE || disk.opens_here,
            None => self.kind != KIND_FILE,
        }
    }

    /// A file's size on disk. `None` for a folder, and for everything the
    /// workspace itself holds.
    fn bytes(&self) -> Option<u64> {
        self.disk
            .as_ref()
            .filter(|_| self.kind != KIND_FOLDER)
            .map(|disk| disk.bytes)
    }

    /// Whether the card draws a miniature laid out from a preview.
    fn has_miniature(&self) -> bool {
        match &self.disk {
            Some(disk) => disk.preview == DiskPreview::Text,
            None => matches!(self.kind, KIND_DOCUMENT | KIND_CANVAS),
        }
    }
}

/// What the page asks the container to do. It never opens anything itself.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    /// Open this item as the Library row would: a page, canvas or folder in a
    /// tab, a file in its app.
    Open(Item),
    /// A breadcrumb was pressed: open that folder.
    OpenFolder(DocumentId),
    /// A card was right-clicked, or a row's `…` pressed: the menu its row
    /// in the Library tree has, at the pointer.
    Menu(Item),
    /// The page's empty space was right-clicked: the menu of the folder the
    /// page shows, as its row in the tree has it, at the pointer. On Home,
    /// the tree's own empty space's.
    FolderMenu,
    /// The person chose how this folder is looked at: its other view, or a
    /// sort from the header's list. The container remembers it for the
    /// folder and hands it back to every page showing it
    /// ([`LibraryPage::set_view`]); the page does not change itself.
    View(LibraryChoice),
    /// Empty-state button: create a document (or disk file) here.
    CreateDocument,
    /// Empty-state button: create a folder here.
    CreateFolder,
    /// Empty-state button: map/attach a local folder from disk to this workspace.
    MapDriveFolder,
    /// Empty-state button: open the Import format menu anchored at `at` in
    /// this view's coordinates.
    Import { at: (f32, f32) },
}

/// A card: the shared [`PreviewTile`] at card size, its preview area showing
/// the item's miniature once there is one, its kind's glyph until then.
struct Card {
    title: String,
    glyph: char,
    selected: bool,
    miniature: Option<Arc<miniature::Miniature>>,
    /// Its miniature's pictures the image cache has decoded.
    pictures: Vec<miniature::Picture>,
    /// An external picture's thumbnail, once it is decoded.
    thumbnail: Option<Arc<vello::peniko::ImageBrush>>,
}

fn card_tile(title: &str, selected: bool, glyph: char) -> PreviewTile<'_> {
    PreviewTile::new(title, selected)
        .with_preview_height(PREVIEW_H)
        .with_glyph(glyph)
}

/// A card's height, from the tile it draws.
fn card_h() -> f32 {
    card_tile("", false, icons::DOCUMENT).height()
}

impl el::Leaf for Card {
    fn measure(&self, _: Option<f32>) -> (f32, f32) {
        (CARD_MIN_W, card_h())
    }

    fn paint(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        at: Rect,
        _: &el::FrameCx,
        state: el::ElState,
    ) {
        let tile = card_tile(&self.title, self.selected, self.glyph).focused(state.focused);
        let miniature = self.miniature.clone();
        let pictures = &self.pictures;
        let thumbnail = self.thumbnail.clone();
        tile.draw(
            scene,
            root,
            engine,
            at,
            state.hovered,
            1.0,
            |scene, root, area| {
                if let Some(miniature) = &miniature {
                    miniature::paint(miniature, scene, root, area, pictures);
                } else if let Some(thumbnail) = &thumbnail {
                    miniature::paint_cover(scene, root, area, thumbnail);
                }
            },
        );
        if self.miniature.is_some() || self.thumbnail.is_some() {
            return;
        }
        // The glyph over the preview area, drawn after the tile with the same
        // engine: the tile's closure cannot borrow it, and the ring and the
        // label never reach the middle of the preview.
        let area = tile.preview_area(at);
        let size = GLYPH;
        let slot = Rect::new(
            area.x + (area.w - size) * 0.5,
            area.y + (area.h - size) * 0.5,
            size,
            size,
        );
        koru_shell_chrome::tabs::draw_icon(
            scene,
            root,
            engine,
            self.glyph,
            slot,
            theme::p().text_dim,
        );
    }
}

/// The glyph a card of `kind` wears beside its name, and over its preview
/// area until a preview arrives — the same marks the Library tree uses.
fn glyph_of(item: &Item) -> char {
    match item.kind {
        KIND_FOLDER => icons::FOLDER,
        KIND_CANVAS => icons::CANVAS,
        KIND_FILE => {
            koru_ui::file_icon::FileIcon::new(item.mime.as_deref(), Some(&item.title)).glyph()
        }
        _ => icons::DOCUMENT,
    }
}

pub struct LibraryPage {
    /// The folder this page shows; `None` is **Home**, the workspace's own
    /// top level (Library PLAN.final piece 5).
    pub folder: Option<DocumentId>,
    /// **The folder on disk this page shows**, for an external folder's
    /// page; `folder` is `None` then, and the page is not Home
    /// ([`is_home`](Self::is_home)).
    pub disk: Option<DirectoryTarget>,
    /// Where Back finds this external folder again: the container's key for
    /// [`disk`](Self::disk), kept here so a place can be named without it.
    pub disk_place: Option<u32>,
    /// An external folder whose listing has not arrived: nothing is said
    /// about its being empty until it has.
    waiting: bool,
    /// The folder document's title root: what the tab's `root()` answers, so
    /// the container's document-tab bookkeeping holds for this tab too. Home
    /// is over no document and has none.
    root: Option<NodeId>,
    title: String,
    /// The path's first step: the workspace's own name (the user, 2026-12-02).
    root_label: String,
    /// The folders above this one, outermost first.
    path: Vec<(DocumentId, String)>,
    /// What the folder holds, in the order the container read it: the
    /// *Manual* sort, and every other sort's last tie-break.
    items: Vec<Item>,
    /// `items` in the order they are shown: folders first, then the rest,
    /// each by the sort in force ([`order::display_order`]).
    order: Vec<usize>,
    /// How many of `order` — its first ones — are folders.
    folders: usize,
    /// The view and the sort in force, as the container last said.
    choice: LibraryChoice,
    /// The sorts the header's list offers here; none until the container
    /// says, and a page with none draws no controls.
    sorts: &'static [LibrarySort],
    /// The header's sort list, while it is open.
    menu: Option<Menu<DropdownOption>>,
    /// The pointer is on the `…` of the row it is over.
    more_hot: bool,
    engine: TextEngine,
    cache: el::TextCache,
    frame: Option<el::Frame>,
    viewport: (f32, f32),
    scroll: f32,
    hot: Option<el::Key>,
    /// The item the keyboard is on, as a position in `order`.
    focus: Option<usize>,
    /// Columns at the last layout, for the arrow keys.
    columns: usize,
    pending: Option<Request>,
    /// The store previews the container has handed this page, by item.
    previews: HashMap<DocumentId, Arc<DocumentPreview>>,
    /// Miniatures laid out from them, kept until the revision moves.
    miniatures: HashMap<DocumentId, (String, Arc<miniature::Miniature>)>,
    /// Where the grid starts inside the scrolled sheet, from the last frame —
    /// what turns the scroll offset into the grid's visible band.
    grid_top: f32,
    /// The same for the shelf of folders above it.
    shelf_top: f32,
    /// The items the last layout built — what the container fetches for.
    in_view: Vec<DocumentId>,
    /// The external files the last layout built that draw a preview.
    disk_in_view: Vec<DiskWant>,
    /// External pictures' thumbnails the container has handed this page,
    /// each with the revision of the file it was made from.
    thumbnails: HashMap<DocumentId, (String, Arc<vello::peniko::ImageBrush>)>,
    /// Whether this page may offer *Map a drive folder* in its empty state
    /// (Home only, when external folders are available in this build).
    can_map_folder: bool,
}

impl LibraryPage {
    pub fn new(folder: DocumentId, root: NodeId) -> Self {
        Self::over(Some(folder), Some(root))
    }

    /// **Home**: the cards of what sits at the workspace's top level — where
    /// the window lands when its last tab is closed (the user's 2026-12-03
    /// note; PLAN.final: "Home opens … when no tab is open").
    pub fn home() -> Self {
        Self::over(None, None)
    }

    /// **An external folder's page**: the folder at `target` on disk. Its
    /// contents come when its listing does ([`set_contents`](Self::set_contents)).
    pub fn disk(target: DirectoryTarget, place: u32) -> Self {
        let mut page = Self::over(None, None);
        page.disk = Some(target);
        page.disk_place = Some(place);
        page.waiting = true;
        page
    }

    /// Whether this is **Home**: the workspace's own top level — no Koru
    /// folder and no folder on disk.
    pub fn is_home(&self) -> bool {
        self.folder.is_none() && self.disk.is_none()
    }

    fn over(folder: Option<DocumentId>, root: Option<NodeId>) -> Self {
        Self {
            folder,
            disk: None,
            disk_place: None,
            waiting: false,
            root,
            title: String::new(),
            root_label: String::new(),
            path: Vec::new(),
            items: Vec::new(),
            order: Vec::new(),
            folders: 0,
            choice: LibraryChoice {
                layout: LibraryLayout::Grid,
                sort: LibrarySort::Manual,
            },
            sorts: &[],
            menu: None,
            more_hot: false,
            engine: TextEngine::new(),
            cache: el::TextCache::default(),
            frame: None,
            viewport: (0.0, 0.0),
            scroll: 0.0,
            hot: None,
            focus: None,
            columns: 1,
            pending: None,
            previews: HashMap::new(),
            miniatures: HashMap::new(),
            grid_top: 0.0,
            shelf_top: 0.0,
            in_view: Vec::new(),
            disk_in_view: Vec::new(),
            thumbnails: HashMap::new(),
            can_map_folder: false,
        }
    }

    /// Tell the page whether its empty state may offer *Map a drive folder*.
    pub fn set_can_map_folder(&mut self, can: bool) -> bool {
        let can = can && self.is_home();
        if self.can_map_folder == can {
            return false;
        }
        self.can_map_folder = can;
        self.cache.clear();
        true
    }

    /// **The external files the last layout built that draw a preview** —
    /// first lines or a picture — which the container reads off the frame
    /// thread. Never a folder, a file Koru cannot read, or one that is not
    /// on this device.
    pub fn disk_in_view(&self) -> &[DiskWant] {
        &self.disk_in_view
    }

    /// Hand the page the thumbnails it has: `thumbnail_of` answers, for an
    /// external picture, the revision it was made from and its pixels.
    /// Answers whether a card will draw differently.
    pub fn set_thumbnails(
        &mut self,
        thumbnail_of: impl Fn(DocumentId) -> Option<(String, Arc<vello::peniko::ImageBrush>)>,
    ) -> bool {
        let mut changed = false;
        for item in &self.items {
            if !item
                .disk
                .as_ref()
                .is_some_and(|disk| disk.preview == DiskPreview::Picture)
            {
                continue;
            }
            let Some((revision, pixels)) = thumbnail_of(item.id) else {
                continue;
            };
            let same = self
                .thumbnails
                .get(&item.id)
                .is_some_and(|(had, _)| *had == revision);
            if !same {
                self.thumbnails.insert(item.id, (revision, pixels));
                changed = true;
            }
        }
        changed
    }

    /// **The items the last layout built** — the cards in view and the
    /// overscan — whose previews the container fetches. Pages and canvases
    /// only: a file and a folder draw no miniature yet.
    pub fn in_view(&self) -> &[DocumentId] {
        &self.in_view
    }

    /// **The pictures the cards in view show**, by content hash — what the
    /// container asks the shell to load into the image cache.
    ///
    /// Read from the previews, never from the miniatures: a miniature is laid
    /// out while drawing, and the shell asks for pictures *before* it draws.
    /// Asked from the miniatures, the frame that brought a preview found no
    /// picture, drew the placeholder, and nothing asked again until the next
    /// event — the picture appeared only after a click elsewhere.
    pub fn wanted_images(&self) -> Vec<String> {
        self.in_view
            .iter()
            .filter_map(|id| self.previews.get(id))
            .flat_map(|preview| preview.nodes.iter().filter_map(miniature::picture_of))
            .cloned()
            .collect()
    }

    /// Hand the page the previews it has: `preview_of` answers for each item.
    /// Answers whether a card will draw differently.
    pub fn set_previews(
        &mut self,
        preview_of: impl Fn(DocumentId) -> Option<Arc<DocumentPreview>>,
    ) -> bool {
        let mut changed = false;
        for item in &self.items {
            if !item.has_miniature() {
                continue;
            }
            let Some(preview) = preview_of(item.id) else {
                continue;
            };
            let same = self
                .previews
                .get(&item.id)
                .is_some_and(|had| had.revision == preview.revision);
            if !same {
                self.previews.insert(item.id, preview);
                changed = true;
            }
        }
        changed
    }

    /// The miniature for `item`, laid out now if its preview moved since.
    fn miniature_of(&mut self, item: &Item, area_w: f32) -> Option<Arc<miniature::Miniature>> {
        let preview = self.previews.get(&item.id)?.clone();
        let sheet_h = miniature::sheet_h_for(area_w.max(1.0), PREVIEW_H);
        // Kept until the document moves — or the card's shape does enough
        // that the sheet would show a different amount of the page.
        if let Some((revision, made)) = self.miniatures.get(&item.id)
            && *revision == preview.revision
            && (made.sheet_h - sheet_h).abs() < miniature::SHEET_W * 0.1
        {
            return Some(made.clone());
        }
        let started = Instant::now();
        let made = if item.kind == KIND_CANVAS {
            miniature::canvas(&mut self.engine, &preview, sheet_h)?
        } else {
            miniature::page(&mut self.engine, &preview, sheet_h)
        };
        if crate::mainview::library_debug() {
            eprintln!(
                "[library] miniature laid out in {} us ({} nodes)",
                started.elapsed().as_micros(),
                preview.nodes.len()
            );
        }
        let made = Arc::new(made);
        self.miniatures
            .insert(item.id, (preview.revision.clone(), made.clone()));
        Some(made)
    }

    /// The folder's title, the folders above it and what it holds, read by the
    /// container from the listing. Answers whether anything drawn changed, so
    /// an unchanged listing costs no layout.
    pub fn set_contents(
        &mut self,
        root_label: String,
        title: String,
        path: Vec<(DocumentId, String)>,
        items: Vec<Item>,
    ) -> bool {
        if self.root_label == root_label
            && self.title == title
            && self.path == path
            && self.items == items
        {
            return false;
        }
        let focused = self.focused_id();
        self.root_label = root_label;
        self.title = title;
        self.path = path;
        self.items = items;
        self.reorder(focused);
        self.cache.clear();
        true
    }

    /// **How this folder is looked at** — cards or rows, and its order —
    /// and the sorts its header offers, as the container remembers them
    /// for the folder. Answers whether anything drawn changed. A new view
    /// or order starts at the top: what was on screen is somewhere else.
    pub fn set_view(&mut self, choice: LibraryChoice, sorts: &'static [LibrarySort]) -> bool {
        if self.choice == choice && self.sorts == sorts {
            return false;
        }
        let moved = self.choice != choice;
        let focused = self.focused_id();
        self.choice = choice;
        self.sorts = sorts;
        self.menu = None;
        self.reorder(focused);
        if moved {
            self.scroll = 0.0;
        }
        self.cache.clear();
        true
    }

    /// The view and the sort in force.
    pub fn view(&self) -> LibraryChoice {
        self.choice
    }

    /// The item the keyboard is on.
    fn focused_id(&self) -> Option<DocumentId> {
        self.focus.and_then(|at| self.shown(at)).map(|item| item.id)
    }

    /// Work the display order out again, keeping the keyboard on the item
    /// it was on wherever that item went.
    fn reorder(&mut self, focused: Option<DocumentId>) {
        (self.order, self.folders) = order::display_order(&self.items, self.choice.sort);
        self.focus = focused.and_then(|id| {
            self.order
                .iter()
                .position(|&index| self.items[index].id == id)
        });
    }

    /// The item at a position of the display order.
    fn shown(&self, at: usize) -> Option<&Item> {
        self.order.get(at).map(|&index| &self.items[index])
    }

    /// Where an item's tile, card or row sits in the display order.
    fn position_of(&self, key: el::Key) -> Option<usize> {
        self.order
            .iter()
            .position(|&index| Self::card_key(&self.items[index]) == key)
    }

    /// An external folder's listing has arrived (or it cannot be reached):
    /// an empty page may now say it is empty. Answers whether that changed.
    pub fn set_listed(&mut self) -> bool {
        std::mem::take(&mut self.waiting)
    }

    #[cfg(test)]
    pub fn is_waiting(&self) -> bool {
        self.waiting
    }

    #[cfg(test)]
    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn items(&self) -> &[Item] {
        &self.items
    }

    /// Where `id`'s tile, card or row shows its name, in this view's
    /// coordinates, while it is on screen: where a rename field goes.
    pub fn card_label_rect(&self, id: DocumentId) -> Option<Rect> {
        let item = self.items.iter().find(|item| item.id == id)?;
        let rect = self.frame.as_ref()?.node(Self::card_key(item))?.rect;
        Some(match self.choice.layout {
            LibraryLayout::List => parts::row_label_rect(rect, self.disk.is_some()),
            LibraryLayout::Grid if item.kind == KIND_FOLDER => parts::tile_label_rect(rect),
            LibraryLayout::Grid => card_tile(&item.title, false, glyph_of(item)).label_rect(rect),
        })
    }

    /// Lay the page out as a draw would, so a test's pointer finds its cards.
    #[cfg(test)]
    pub(crate) fn lay_out_for_test(&mut self) {
        let tree = self.tree(&ImageCache::new());
        self.frame = Some(tree.layout(
            &mut self.engine,
            &mut self.cache,
            Rect::new(0.0, 0.0, self.viewport.0, self.viewport.1),
            el::FrameCx::root(),
        ));
    }

    /// Where the header's view button and its sort field are, for a test's
    /// pointer: `None` until the page is laid out with them.
    #[cfg(test)]
    pub(crate) fn header_controls_for_test(&self) -> Option<(Rect, Rect)> {
        let frame = self.frame.as_ref()?;
        Some((frame.node(VIEW_KEY)?.rect, frame.node(SORT_KEY)?.rect))
    }

    #[cfg(test)]
    pub(crate) fn frame_node_rect_for_test(&self, key: el::Key) -> Option<Rect> {
        Some(self.frame.as_ref()?.node(key)?.rect)
    }

    pub fn take_request(&mut self) -> Option<Request> {
        self.pending.take()
    }

    fn card_key(item: &Item) -> el::Key {
        el::Key::model(item.id.as_uuid().as_u128(), "card")
    }

    fn crumb_key(id: DocumentId) -> el::Key {
        el::Key::model(id.as_uuid().as_u128(), "crumb")
    }

    fn grid() -> CardGrid {
        CardGrid {
            min_card_w: CARD_MIN_W,
            gap: CARD_GAP,
            card_h: card_h(),
            overscan_rows: OVERSCAN_ROWS,
        }
    }

    /// The shelf of folders: the cards' own columns, one line tall.
    fn shelf() -> CardGrid {
        CardGrid {
            card_h: parts::TILE_H,
            ..Self::grid()
        }
    }

    /// The list: one column as wide as the page, rows edge to edge.
    fn rows() -> CardGrid {
        CardGrid {
            min_card_w: f32::INFINITY,
            gap: 0.0,
            card_h: parts::ROW_H,
            overscan_rows: LIST_OVERSCAN,
        }
    }

    /// The width the sheet's padding leaves for the grid.
    fn width(&self) -> f32 {
        (self.viewport.0 - 2.0 * PAGE_PAD_W).max(0.0)
    }

    /// `grid` over `count` items whose first row is at `top` in the sheet.
    fn band(&self, grid: CardGrid, count: usize, top: f32) -> GridLayout {
        grid.layout(self.width(), count, self.scroll - top, self.viewport.1)
    }

    #[cfg(test)]
    fn columns_for(width: f32) -> usize {
        Self::grid()
            .layout((width - 2.0 * PAGE_PAD_W).max(0.0), 0, 0.0, 0.0)
            .columns
    }

    fn tree(&mut self, images: &ImageCache) -> el::El {
        let lang = crate::format::lang();
        let header = self.header(lang);
        let body = match self.choice.layout {
            LibraryLayout::Grid => self.grid_body(lang, images),
            LibraryLayout::List => self.list_body(lang),
        };
        el::col("Library page").child(
            el::scroll_y("Library scroll")
                .fill()
                .offset(self.scroll)
                .scrollbar()
                .child(
                    el::col("Library sheet")
                        .pad(Space::S8)
                        .gap(Space::S6)
                        .child(header)
                        .child(body),
                ),
        )
    }

    /// The path and the title, and at their end the two controls: what the
    /// page is sorted by, and the button for its other view.
    fn header(&mut self, lang: Lang) -> el::El {
        // The path: *Library*, then each folder above this one, pressable.
        // Home is the top and has none: its title is the workspace's name.
        let mut crumbs = el::row("Library breadcrumb")
            .gap(Space::S1)
            .items_center()
            .child(
                el::text(if self.root_label.is_empty() {
                    t(lang, Label::LibraryTitle).to_owned()
                } else {
                    self.root_label.clone()
                })
                .role(theme::roles::HINT),
            );
        for (id, title) in &self.path {
            crumbs = crumbs.child(el::text("/").role(theme::roles::HINT)).child(
                el::text(shown_name(lang, title))
                    .role(theme::roles::HINT)
                    .id(Self::crumb_key(*id))
                    .hit()
                    .semantics(el::Role::Button)
                    .name_text(shown_name(lang, title))
                    .action(el::Action::Click),
            );
        }

        let mut heading = el::col("Library heading").gap(Space::S1).fill();
        if !self.is_home() {
            heading = heading.child(crumbs);
        }
        let heading = heading.child(
            el::text(shown_name(lang, &self.title))
                .role(theme::roles::PAGE_TITLE)
                .truncate()
                .semantics(el::Role::Heading)
                .name_text(shown_name(lang, &self.title)),
        );

        let mut header = el::row("Library header")
            .gap(Space::S2)
            .items_end()
            .child(heading);
        if self.sorts.is_empty() || (self.is_home() && self.order.is_empty()) {
            return header;
        }
        // As wide as its widest value, so choosing an order does not move
        // the button beside it.
        let values: Vec<DropdownOption> = self
            .sorts
            .iter()
            .map(|sort| DropdownOption::new(sort_field(lang, *sort), false))
            .collect();
        let width = Dropdown::width_for(&mut self.engine, &values);
        let label = sort_field(lang, self.choice.sort);
        header = header.child(
            el::leaf(
                "Library sort",
                parts::SortField {
                    label: label.clone(),
                    width,
                    open: self.menu.is_some(),
                },
            )
            .semantic()
            .id(SORT_KEY)
            .semantics(el::Role::Button)
            .name_text(label)
            .hit()
            .action(el::Action::Click),
        );
        let (glyph, name) = match self.choice.layout {
            LibraryLayout::Grid => (LIST_GLYPH, Label::LibraryViewAsList),
            LibraryLayout::List => (GRID_GLYPH, Label::LibraryViewAsGrid),
        };
        header.child(
            el::leaf("Library view", parts::ViewToggle { glyph })
                .semantic()
                .id(VIEW_KEY)
                .semantics(el::Role::Button)
                .name(name)
                .hit()
                .action(el::Action::Click),
        )
    }

    /// What an empty page shows once it is known to be empty:
    /// - **Home** (empty workspace): one quiet drop-zone placeholder with
    ///   direct starter actions.
    /// - **A folder** (empty subfolder or disk folder): the quiet single-line
    ///   hint Koru already uses, keeping the header's sort and view controls.
    fn empty_hint(&mut self, lang: Lang) -> Option<el::El> {
        if !self.order.is_empty() || self.waiting {
            return None;
        }
        if !self.is_home() {
            return Some(el::text(t(lang, Label::LibraryFolderEmpty)).role(theme::roles::HINT));
        }
        let doc_label = t(lang, Label::LibraryEmptyCreateDocument).to_owned();
        let folder_label = t(lang, Label::LibraryEmptyCreateFolder).to_owned();
        let map_label = t(lang, Label::LibraryEmptyMapFolder).to_owned();
        let import_label = t(lang, Label::LibraryEmptyImportFrom).to_owned();

        let doc_btn = parts::EmptyActionButton::new(
            &mut self.engine,
            doc_label.clone(),
            icons::DOCUMENT,
            None,
            false,
        );
        let folder_btn = parts::EmptyActionButton::new(
            &mut self.engine,
            folder_label.clone(),
            icons::FOLDER,
            None,
            false,
        );
        let map_tint = FolderTint::of(Some(crate::panes::directory_tree::EXTERNAL_FOLDER_ACCENT));
        let map_btn = self.can_map_folder.then(|| {
            parts::EmptyActionButton::new(
                &mut self.engine,
                map_label.clone(),
                icons::FOLDER,
                Some(map_tint),
                false,
            )
        });
        let import_btn = parts::EmptyActionButton::new(
            &mut self.engine,
            import_label.clone(),
            icons::IMPORT,
            None,
            true,
        );

        let narrow = self.width() < EMPTY_STACK_W;
        let mut actions = if narrow {
            el::col("Library empty actions")
                .gap(Space::S2)
                .items_center()
        } else {
            el::row("Library empty actions")
                .gap(Space::S2_5)
                .items_center()
        };
        actions = actions
            .child(
                el::leaf("Empty create document", doc_btn)
                    .semantic()
                    .id(EMPTY_DOC_KEY)
                    .semantics(el::Role::Button)
                    .name_text(doc_label)
                    .hit()
                    .focusable()
                    .action(el::Action::Click),
            )
            .child(
                el::leaf("Empty create folder", folder_btn)
                    .semantic()
                    .id(EMPTY_FOLDER_KEY)
                    .semantics(el::Role::Button)
                    .name_text(folder_label)
                    .hit()
                    .focusable()
                    .action(el::Action::Click),
            );
        if let Some(btn) = map_btn {
            actions = actions.child(
                el::leaf("Empty map drive folder", btn)
                    .semantic()
                    .id(EMPTY_MAP_KEY)
                    .semantics(el::Role::Button)
                    .name_text(map_label)
                    .hit()
                    .focusable()
                    .action(el::Action::Click),
            );
        }

        let mut import_row = el::row("Library empty import")
            .gap(Space::S2)
            .items_center()
            .child(
                el::text(t(lang, Label::LibraryEmptyOr))
                    .role(theme::roles::HINT)
                    .ink(theme::Ink::Hint),
            )
            .child(
                el::leaf("Empty import", import_btn)
                    .semantic()
                    .id(EMPTY_IMPORT_KEY)
                    .semantics(el::Role::Button)
                    .name_text(import_label)
                    .hit()
                    .focusable()
                    .action(el::Action::Click),
            );
        if !narrow {
            let sources = import_sources_hint();
            if !sources.is_empty() {
                import_row = import_row.child(
                    el::text(sources)
                        .role(theme::roles::HINT)
                        .ink(theme::Ink::Hint),
                );
            }
        }

        let box_w = self.width().min(EMPTY_BOX_MAX_W).max(240.0);
        let empty_box = el::col("Library empty box")
            .w(el::Length::Runtime(box_w, "empty drop-zone box width"))
            .bg(theme::Surface::Ground)
            .radius(theme::Radius::L)
            .pad_x(Space::S8)
            .pad_y(Space::S8)
            .gap(Space::S5)
            .items_center()
            .child(el::leaf("Empty folder badge", parts::EmptyBadge).decorative())
            .child(
                el::col("Library empty copy")
                    .gap(Space::S1_5)
                    .items_center()
                    .child(
                        el::text(t(lang, Label::LibraryWorkspaceEmptyHeading))
                            .role(theme::roles::POPOVER_HEADING)
                            .weight(theme::FontWeight::SemiBold)
                            .ink(theme::Ink::Primary),
                    )
                    .child(
                        el::text(t(lang, Label::LibraryEmptyDropHint))
                            .role(theme::roles::ROW)
                            .ink(theme::Ink::Secondary)
                            .wrap(),
                    ),
            )
            .child(actions)
            .child(import_row);

        // Centre horizontally and give breathing room below the title.
        let top_pad = ((self.viewport.1 - 360.0) * 0.25).clamp(24.0, 120.0);
        Some(
            el::col("Library empty state")
                .items_center()
                .child(el::boxed("Library empty lead").h(el::Length::Runtime(
                    top_pad,
                    "empty state vertical centring",
                )))
                .child(empty_box),
        )
    }

    /// **The grid**: the folders as a shelf of one-line tiles, then a card
    /// for everything that is not a folder, on the same columns.
    ///
    /// Each builds the rows in view, and replaces its whole accessibility
    /// subtree with them (`ATTENTION.document-delete.md`): a row scrolled
    /// out is not patched, it is simply not built.
    fn grid_body(&mut self, lang: Lang, images: &ImageCache) -> el::El {
        let cards = self.order.len() - self.folders;
        let shelf = self.band(Self::shelf(), self.folders, self.shelf_top);
        let layout = self.band(Self::grid(), cards, self.grid_top);
        let columns = layout.columns;
        self.columns = columns;

        let mut body = el::col("Library body").gap(Space::S5);
        if let Some(hint) = self.empty_hint(lang) {
            body = body.child(hint);
        }

        if self.folders > 0 {
            let mut list = el::col("Library folders")
                .semantics(el::Role::List)
                .name(Label::LibraryFolders);
            if shelf.space_above > 0.0 {
                list = list.child(el::boxed("Library folders above").h(el::Length::Runtime(
                    shelf.space_above,
                    "folder rows above the view",
                )));
            }
            let built = shelf.items(self.folders);
            for (at, chunk) in self.order[built].chunks(columns).enumerate() {
                let mut row = el::row("Library folder row").gap(Space::S3);
                for &index in chunk {
                    let item = &self.items[index];
                    let title = shown_name(lang, &item.title);
                    let count = item
                        .count
                        .map(|count| koru_i18n::number::decimal(lang, count as u64))
                        .unwrap_or_default();
                    // A screen reader hears the number the tile shows.
                    let spoken = if count.is_empty() {
                        title.clone()
                    } else {
                        format!("{title}, {count}")
                    };
                    row = row.child(
                        el::leaf(
                            "Library folder",
                            parts::FolderTile {
                                title,
                                tint: item.tint,
                                count,
                                min_w: CARD_MIN_W,
                            },
                        )
                        .semantic()
                        .fill()
                        .id(Self::card_key(item))
                        .semantics(el::Role::ListItem)
                        .name_text(spoken)
                        .hit()
                        .focusable()
                        .action(el::Action::Click),
                    );
                }
                // A short last row keeps every tile the width of the others.
                for _ in chunk.len()..columns {
                    row = row.child(el::spacer().fill());
                }
                // The gap under every row but the shelf's last: the space
                // before the cards is the body's own.
                if shelf.rows.start + at + 1 < shelf.rows_total {
                    row = row.pad_bottom(Space::S3);
                }
                list = list.child(row);
            }
            if shelf.space_below > 0.0 {
                list = list.child(el::boxed("Library folders below").h(el::Length::Runtime(
                    shelf.space_below,
                    "folder rows below the view",
                )));
            }
            body = body.child(list);
        }

        let built = layout.items(cards);
        let items: Vec<Item> = self.order[self.folders..][built]
            .iter()
            .map(|&index| self.items[index].clone())
            .collect();
        self.in_view = items
            .iter()
            .filter(|item| item.disk.is_none() && item.has_miniature())
            .map(|item| item.id)
            .collect();
        self.disk_in_view = items
            .iter()
            .filter_map(|item| {
                let disk = item.disk.as_ref()?;
                (disk.preview != DiskPreview::Icon).then(|| DiskWant {
                    id: item.id,
                    target: disk.target.clone(),
                    preview: disk.preview,
                    bytes: disk.bytes,
                    markdown: disk.markdown,
                })
            })
            .collect();
        if cards == 0 {
            return body;
        }

        let mut grid = el::col("Library cards")
            .semantics(el::Role::List)
            .name(Label::LibraryContents);
        if layout.space_above > 0.0 {
            grid = grid.child(el::boxed("Library rows above").h(el::Length::Runtime(
                layout.space_above,
                "card rows above the view",
            )));
        }
        let card_w = layout.card_w;
        for (at, chunk) in items.chunks(columns).enumerate() {
            let mut row = el::row("Library card row").gap(Space::S3);
            for item in chunk {
                let miniature = self.miniature_of(item, card_w);
                let pictures = miniature
                    .as_deref()
                    .map(|made| miniature::pictures(made, card_w, images))
                    .unwrap_or_default();
                row = row.child(
                    el::leaf(
                        "Library card",
                        Card {
                            title: shown_name(lang, &item.title),
                            glyph: glyph_of(item),
                            selected: false,
                            miniature,
                            pictures,
                            thumbnail: self
                                .thumbnails
                                .get(&item.id)
                                .map(|(_, pixels)| pixels.clone()),
                        },
                    )
                    .semantic()
                    .fill()
                    .id(Self::card_key(item))
                    .semantics(el::Role::ListItem)
                    .name_text(shown_name(lang, &item.title))
                    .hit()
                    .focusable()
                    .action(el::Action::Click),
                );
            }
            // A short last row keeps every card the width of the others.
            for _ in chunk.len()..columns {
                row = row.child(el::spacer().fill());
            }
            if layout.rows.start + at + 1 < layout.rows_total {
                row = row.pad_bottom(Space::S3);
            }
            grid = grid.child(row);
        }
        if layout.space_below > 0.0 {
            grid = grid.child(el::boxed("Library rows below").h(el::Length::Runtime(
                layout.space_below,
                "card rows below the view",
            )));
        }
        body.child(grid)
    }

    /// **The list**: one row an item, folders first, under a strip of
    /// headings. The date is when the item last changed — or when it was
    /// last opened, while the page is sorted by that. A folder on disk adds
    /// its files' sizes. No row draws a preview, so none is asked for.
    fn list_body(&mut self, lang: Lang) -> el::El {
        let count = self.order.len();
        let layout = self.band(Self::rows(), count, self.grid_top);
        self.columns = 1;
        self.in_view.clear();
        self.disk_in_view.clear();

        let mut list = el::col("Library list");
        if let Some(hint) = self.empty_hint(lang) {
            return list.child(hint);
        }
        let sized = self.disk.is_some();
        let by_opened = self.choice.sort == LibrarySort::Opened;
        if count > 0 {
            list = list.child(
                el::leaf(
                    "Library list headings",
                    parts::ListHead {
                        name: t(lang, Label::LibrarySortName),
                        date: t(
                            lang,
                            if by_opened {
                                Label::LibrarySortOpened
                            } else {
                                Label::LibrarySortModified
                            },
                        ),
                        size: sized.then(|| t(lang, Label::LibrarySortSize)),
                    },
                )
                .decorative(),
            );
        }

        let now = koru_workspace::open::now_ms();
        let mut rows = el::col("Library cards")
            .semantics(el::Role::List)
            .name(Label::LibraryContents);
        if layout.space_above > 0.0 {
            rows = rows.child(el::boxed("Library rows above").h(el::Length::Runtime(
                layout.space_above,
                "list rows above the view",
            )));
        }
        for &index in &self.order[layout.items(count)] {
            let item = &self.items[index];
            let key = Self::card_key(item);
            let when = if by_opened {
                item.opened_ms
            } else {
                item.changed_ms
            };
            rows = rows.child(
                el::leaf(
                    "Library row",
                    parts::ListRow {
                        title: shown_name(lang, &item.title),
                        glyph: glyph_of(item),
                        tint: (item.kind == KIND_FOLDER).then_some(item.tint),
                        date: when
                            .map(|then| when_text(lang, then, now))
                            .unwrap_or_default(),
                        size: item
                            .bytes()
                            .map(|bytes| koru_i18n::number::bytes(lang, bytes))
                            .unwrap_or_default(),
                        sized,
                        more_hot: self.more_hot && self.hot == Some(key),
                    },
                )
                .semantic()
                .id(key)
                .semantics(el::Role::ListItem)
                .name_text(shown_name(lang, &item.title))
                .hit()
                .focusable()
                .action(el::Action::Click),
            );
        }
        if layout.space_below > 0.0 {
            rows = rows.child(el::boxed("Library rows below").h(el::Length::Runtime(
                layout.space_below,
                "list rows below the view",
            )));
        }
        list.child(rows)
    }

    fn press(&mut self, key: el::Key) -> bool {
        if key == EMPTY_DOC_KEY {
            self.pending = Some(Request::CreateDocument);
            return true;
        }
        if key == EMPTY_FOLDER_KEY {
            self.pending = Some(Request::CreateFolder);
            return true;
        }
        if key == EMPTY_MAP_KEY {
            self.pending = Some(Request::MapDriveFolder);
            return true;
        }
        if key == EMPTY_IMPORT_KEY {
            let at = self
                .frame
                .as_ref()
                .and_then(|frame| frame.node(EMPTY_IMPORT_KEY))
                .map(|node| (node.rect.x, node.rect.y + node.rect.h + 4.0))
                .unwrap_or((0.0, 0.0));
            self.pending = Some(Request::Import { at });
            return true;
        }
        if let Some(item) = self.position_of(key).and_then(|at| self.shown(at)) {
            self.pending = Some(Request::Open(item.clone()));
            return true;
        }
        if let Some((id, _)) = self.path.iter().find(|(id, _)| Self::crumb_key(*id) == key) {
            self.pending = Some(Request::OpenFolder(*id));
            return true;
        }
        false
    }

    /// Whether the point is on the `…` of the list row `key` names.
    fn on_more(&self, key: el::Key, x: f32, y: f32) -> bool {
        self.choice.layout == LibraryLayout::List
            && self.position_of(key).is_some()
            && self
                .frame
                .as_ref()
                .and_then(|frame| frame.node(key))
                .is_some_and(|node| parts::row_more_rect(node.rect).contains(x, y))
    }

    /// Open the header's list of sorts under its field, on the one in force.
    fn open_sort_menu(&mut self) {
        let Some(field) = self
            .frame
            .as_ref()
            .and_then(|frame| frame.node(SORT_KEY))
            .map(|node| node.rect)
        else {
            return;
        };
        let lang = crate::format::lang();
        let options = self
            .sorts
            .iter()
            .map(|sort| DropdownOption::new(t(lang, sort_label(*sort)), *sort == self.choice.sort))
            .collect();
        self.menu = Some(Dropdown::menu(&mut self.engine, field, options));
    }

    /// The open list's answer to a press: a row chooses its sort, anything
    /// else closes the list. Either way the press is the list's.
    fn press_menu(&mut self, x: f32, y: f32) -> bool {
        let Some(menu) = self.menu.take() else {
            return false;
        };
        if let Some(row) = menu.item_at(self.viewport, x, y) {
            self.choose_sort(row);
        }
        true
    }

    fn choose_sort(&mut self, row: usize) {
        if let Some(sort) = self.sorts.get(row).copied()
            && sort != self.choice.sort
        {
            self.pending = Some(Request::View(LibraryChoice {
                layout: self.choice.layout,
                sort,
            }));
        }
    }

    fn move_focus(&mut self, by: Step) -> bool {
        if self.order.is_empty() {
            return false;
        }
        // The list is one column with no shelf: every arrow is one row.
        let (folders, columns) = match self.choice.layout {
            LibraryLayout::Grid => (self.folders, self.columns),
            LibraryLayout::List => (0, 1),
        };
        let next = match self.focus {
            None => 0,
            Some(at) => order::step(at, by, folders, self.order.len(), columns),
        };
        let changed = self.focus != Some(next);
        self.focus = Some(next);
        changed
    }
}

/// An item's name as the page says it: its title, or the word for one that
/// has none yet.
fn shown_name(lang: Lang, title: &str) -> String {
    if title.is_empty() {
        t(lang, Label::DocUntitled).to_owned()
    } else {
        title.to_owned()
    }
}

/// Comma-separated list of the content formats Koru can import, shown beside
/// the empty-state *Import from…* button.
fn import_sources_hint() -> String {
    koru_workspace_host::formats::import_menu_formats()
        .into_iter()
        .filter_map(|descriptor| descriptor.menu_name)
        .collect::<Vec<_>>()
        .join(", ")
}

/// The name of a sort, as the header's list and the list's headings say it.
fn sort_label(sort: LibrarySort) -> Label {
    match sort {
        LibrarySort::Manual => Label::LibrarySortManual,
        LibrarySort::Name => Label::LibrarySortName,
        LibrarySort::Modified => Label::LibrarySortModified,
        LibrarySort::Opened => Label::LibrarySortOpened,
        LibrarySort::Size => Label::LibrarySortSize,
    }
}

/// What the header's sort field says: "Sort: Last opened".
fn sort_field(lang: Lang, sort: LibrarySort) -> String {
    t(lang, Label::LibrarySortBy).replace("{}", t(lang, sort_label(sort)))
}

/// A moment as a list's date column says it: how long ago for the last
/// month, the day itself before that, with its year once that differs.
fn when_text(lang: Lang, then_ms: i64, now_ms: i64) -> String {
    if now_ms - then_ms < RELATIVE_FOR_MS {
        return koru_i18n::time::relative_long(lang, then_ms, now_ms);
    }
    match (
        crate::format::local_parts(then_ms),
        crate::format::local_parts(now_ms),
    ) {
        (Some(then), Some(now)) => {
            koru_i18n::time::absolute_date(lang, then, then.year != now.year)
        }
        _ => String::new(),
    }
}

impl View for LibraryPage {
    fn key(&mut self, _: &mut WorkspaceDoc, key: &Key, _: Option<&str>, _: ModifiersState) -> bool {
        // The open list of sorts has the keyboard until it closes.
        if let Some(menu) = self.menu.as_mut() {
            let enabled = vec![true; menu.items().len()];
            match key {
                Key::Named(NamedKey::ArrowDown) => menu.step(&enabled, 1),
                Key::Named(NamedKey::ArrowUp) => menu.step(&enabled, -1),
                Key::Named(NamedKey::Escape) => self.menu = None,
                Key::Named(NamedKey::Enter | NamedKey::Space) => {
                    if let Some(row) = self.menu.take().and_then(|menu| menu.hover) {
                        self.choose_sort(row);
                    }
                }
                _ => return false,
            }
            return true;
        }
        match key {
            Key::Named(NamedKey::ArrowRight) => self.move_focus(Step::Next),
            Key::Named(NamedKey::ArrowLeft) => self.move_focus(Step::Previous),
            Key::Named(NamedKey::ArrowDown) => self.move_focus(Step::Down),
            Key::Named(NamedKey::ArrowUp) => self.move_focus(Step::Up),
            Key::Named(NamedKey::Home) => {
                self.focus = (!self.order.is_empty()).then_some(0);
                true
            }
            Key::Named(NamedKey::End) => {
                self.focus = self.order.len().checked_sub(1);
                true
            }
            Key::Named(NamedKey::Enter | NamedKey::Space) => {
                match self.focus.and_then(|at| self.shown(at)).cloned() {
                    Some(item) => {
                        self.pending = Some(Request::Open(item));
                        true
                    }
                    None => false,
                }
            }
            Key::Named(NamedKey::Escape) => {
                let had = self.focus.is_some();
                self.focus = None;
                had
            }
            _ => false,
        }
    }

    fn mouse_down(&mut self, _: &mut WorkspaceDoc, x: f32, y: f32, _: bool) -> bool {
        if self.menu.is_some() {
            return self.press_menu(x, y);
        }
        let Some(hit) = self.frame.as_ref().and_then(|f| f.hit_at(x, y)) else {
            return false;
        };
        if hit == SORT_KEY {
            self.open_sort_menu();
            return true;
        }
        if hit == VIEW_KEY {
            self.pending = Some(Request::View(LibraryChoice {
                layout: self.choice.layout.other(),
                sort: self.choice.sort,
            }));
            return true;
        }
        if let Some(at) = self.position_of(hit) {
            self.focus = Some(at);
            let item = self.items[self.order[at]].clone();
            // A row's `…` opens the menu a right-click on the row does.
            if self.on_more(hit, x, y) {
                self.pending = Some(Request::Menu(item));
                return true;
            }
            // **A file is chosen by a click and opened by a double-click**:
            // it opens in another app, and a single click sending the person
            // out of Koru is the surprise the Library row never made either.
            // A text file on disk opens here, as its row in the tree does.
            if !item.opens_on_click() {
                return true;
            }
        }
        self.press(hit)
    }

    /// **A right-click on a tile, a card or a row** asks for the menu the
    /// item's row in the Library tree has (the user, 2026-12-06: "Right
    /// click should have the same context as on the pane"). The item becomes
    /// the keyboard's, as a press makes it. **On the page's empty space** it
    /// asks for the menu of the folder the page shows (the user,
    /// 2026-12-22), so *New file* and *New folder* are a right-click away
    /// below the last row. On a header control, no menu.
    fn context_menu(&mut self, _: &mut WorkspaceDoc, x: f32, y: f32) -> bool {
        if self.menu.take().is_some() {
            return true;
        }
        let Some(hit) = self.frame.as_ref().and_then(|f| f.hit_at(x, y)) else {
            self.pending = Some(Request::FolderMenu);
            return true;
        };
        let Some(at) = self.position_of(hit) else {
            return false;
        };
        self.focus = Some(at);
        self.pending = Some(Request::Menu(self.items[self.order[at]].clone()));
        true
    }

    fn mouse_move(&mut self, x: f32, y: f32) -> bool {
        if let Some(menu) = self.menu.as_mut() {
            let hover = menu.item_at(self.viewport, x, y).or(menu.hover);
            let changed = hover != menu.hover;
            menu.hover = hover;
            return changed;
        }
        let hot = self.frame.as_ref().and_then(|f| f.hit_at(x, y));
        let more_hot = hot.is_some_and(|key| self.on_more(key, x, y));
        let changed = self.hot != hot || self.more_hot != more_hot;
        self.hot = hot;
        self.more_hot = more_hot;
        changed
    }

    fn mouse_up(&mut self, _: &mut WorkspaceDoc) -> bool {
        false
    }

    fn mouse_double_click(&mut self, _: &WorkspaceDoc, x: f32, y: f32) -> bool {
        if self.menu.is_some() {
            return false;
        }
        let Some(hit) = self.frame.as_ref().and_then(|f| f.hit_at(x, y)) else {
            return false;
        };
        // A row's `…` opened its menu on the first click.
        if self.on_more(hit, x, y) {
            return false;
        }
        // The file a click only chose. Anything else opened on the first
        // click, and opening it again would be a second tab's worth of work.
        match self.position_of(hit).and_then(|at| self.shown(at)) {
            Some(item) if !item.opens_on_click() => {
                self.pending = Some(Request::Open(item.clone()));
                true
            }
            _ => false,
        }
    }

    fn scroll_by(&mut self, delta: MouseScrollDelta) {
        let dy = match delta {
            MouseScrollDelta::LineDelta(_, y) => y * LINE_SCROLL,
            MouseScrollDelta::PixelDelta(p) => p.y as f32,
        };
        // The list of sorts hangs from a field the scroll moves away.
        self.menu = None;
        // Layout clamps the offset to the content; here it only stops at the
        // top so a long upward fling does not have to be undone.
        self.scroll = (self.scroll - dy).max(0.0);
    }

    fn cursor_icon(&self) -> CursorIcon {
        CursorIcon::Default
    }

    fn set_viewport(&mut self, w: f32, h: f32) {
        self.viewport = (w, h);
    }

    fn adopt(&mut self, _: &WorkspaceDoc) {}

    fn reseat(&mut self, _: &WorkspaceDoc) {}

    fn invalidate(&mut self) {
        self.cache.clear();
        // Colours and fonts are baked into a miniature's scene.
        self.miniatures.clear();
    }

    fn animating(&self) -> bool {
        false
    }

    fn maintenance_deadline(&self) -> Option<Instant> {
        None
    }

    fn maintain(&mut self, _: &mut WorkspaceDoc, _: Instant) -> bool {
        false
    }

    fn document_root(&self) -> Option<NodeId> {
        self.root
    }

    fn draw(
        &mut self,
        scene: &mut Scene,
        _: &koru_workspace::Workspace,
        images: &ImageCache,
        root: Affine,
        _: bool,
        _: (f32, f32),
    ) {
        let _scope = koru_draw::inspect::scope(
            "Library page",
            "container",
            root,
            koru_draw::scene::rect(0.0, 0.0, self.viewport.0, self.viewport.1),
            |_| {},
        );
        let focused = self.focus.and_then(|at| self.shown(at)).map(Self::card_key);
        let tree = self.tree(images);
        let frame = tree.layout(
            &mut self.engine,
            &mut self.cache,
            Rect::new(0.0, 0.0, self.viewport.0, self.viewport.1),
            el::FrameCx::root().with_interaction(el::Interaction {
                hot: self.hot,
                focused,
                pressed: None,
            }),
        );
        frame.paint(&tree, scene, root, &mut self.engine);
        if let Some(empty_box) = frame.rect_of("Library empty box") {
            parts::paint_empty_box_border(scene, root, empty_box);
        }
        if let Some(grid) = frame.rect_of("Library cards") {
            self.grid_top = grid.y + self.scroll;
        }
        if let Some(shelf) = frame.rect_of("Library folders") {
            self.shelf_top = shelf.y + self.scroll;
        }
        self.frame = Some(frame);
        // The list of sorts, over the page it hangs from.
        if let Some(menu) = self.menu.as_ref() {
            let enabled = vec![true; menu.items().len()];
            menu.draw(scene, root, &mut self.engine, self.viewport, &enabled);
        }
    }
}

#[cfg(test)]
mod tests;
