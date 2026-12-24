// SPDX-License-Identifier: MPL-2.0

//! **The container's half of the Library** (Library PLAN.final §5.1–§5.3):
//! which document tab is a folder, how a folder is made, what a folder page is
//! fed, and what its cards ask for.
//!
//! A folder is an ordinary document under the manifest kind [`KIND_FOLDER`],
//! opened as a canvas is: every door that builds a document tab asks
//! `MainView::document_view`, which builds a [`LibraryPage`] for a folder, and
//! the tab persists as `TabRef::Document`. The page is host-fed — it reads no
//! manifest of its own — so this file is where it gets its title, its path and
//! its children, once per listing push.
//!
//! Kept out of `mod.rs`, which gets one-line arms that call in here.

use koru_core::explore::{ExploreEntry, KIND_CANVAS, KIND_DOCUMENT, KIND_FILE, KIND_FOLDER};
use koru_core::schema::WorkspaceDoc;
use koru_core::{DocumentId, NodeId};
use koru_editor::Editing as _;
use koru_workspace::Workspace;
use koru_workspace_host::{PaneRequest, View};

use super::MainView;

mod disk_previews;
mod previews;
mod times;
pub(super) use disk_previews::DiskPreviews;
pub(super) use previews::LibraryPreviews;
pub(super) use times::LibraryTimes;

/// The largest picture on disk a card reads for its thumbnail.
pub(super) const MAX_PICTURE_BYTES: u64 = 32 * 1024 * 1024;

/// Document links' hover cards: the pages they asked for, and each one's
/// first screen as drawn, with the preview revision it was drawn from.
#[derive(Default)]
pub(super) struct LinkCardPreviews {
    wanted: std::collections::HashSet<DocumentId>,
    drawn: std::collections::HashMap<DocumentId, (String, koru_editor::view_state::PagePreview)>,
}

/// `KORU_LIBRARY_DEBUG`: the Library's fetches, cache and miniature timings.
pub(crate) fn library_debug() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| koru_env::switch(koru_env::name::KORU_LIBRARY_DEBUG))
}
use super::new_document::NewDocument;
use super::tab::TabView;
use crate::library_page::{Item, LibraryPage, Request};
use koru_draw::pill::FolderTint;
use koru_workspace_host::library_view::{LibraryLayout, LibraryPlace, LibrarySort};

/// How far up a parent chain a folder's newest change is carried: far
/// deeper than anyone nests, and a bound a cycle in the data cannot outrun.
const MAX_FOLDER_DEPTH: usize = 64;

/// The folder `page` shows, as its view is remembered under. `None` for
/// Home with no workspace open: there is nothing to remember it for.
pub(super) fn library_place(
    page: &LibraryPage,
    workspace: Option<koru_core::WorkspaceId>,
) -> Option<LibraryPlace> {
    if let Some(disk) = &page.disk {
        return Some(LibraryPlace::Disk(disk.clone()));
    }
    match page.folder {
        Some(folder) => Some(LibraryPlace::Folder(folder)),
        None => workspace.map(LibraryPlace::Home),
    }
}

/// The kinds a folder page shows: everything a person files.
fn shown_in_a_folder(kind: &str) -> Option<&'static str> {
    match kind {
        KIND_DOCUMENT => Some(KIND_DOCUMENT),
        KIND_CANVAS => Some(KIND_CANVAS),
        KIND_FILE => Some(KIND_FILE),
        KIND_FOLDER => Some(KIND_FOLDER),
        _ => None,
    }
}

impl MainView {
    fn listed_entry(&self, document: DocumentId) -> Option<&ExploreEntry> {
        self.entries.as_ref()?.iter().find(|e| e.id == document)
    }

    /// Whether the listing this window was last handed names `document` as a
    /// folder.
    pub(super) fn is_folder_document(&self, document: DocumentId) -> bool {
        self.listed_entry(document)
            .is_some_and(|entry| entry.kind == KIND_FOLDER)
    }

    /// Whether the listing names this Library row as a **file** — asked of
    /// the listing rather than the drawn rows, which may not be rebuilt yet.
    pub(super) fn is_listed_file(&self, node: NodeId) -> bool {
        self.listed_entry(DocumentId::from_uuid(node.as_uuid()))
            .is_some_and(|entry| entry.kind == KIND_FILE)
    }

    /// **The folder whose page is in front**, where a new or imported item
    /// lands (PLAN.final Q6); `None` files it at the root.
    pub(super) fn folder_in_front(&self) -> Option<DocumentId> {
        match &self.tabs().active_tab().view {
            TabView::Library(page) => page.folder,
            _ => None,
        }
    }

    /// *New folder…*: ask for its name, then make it where the person is.
    pub(super) fn new_folder(&mut self) -> bool {
        self.menu = None;
        if self.new_document.is_some() {
            return false;
        }
        let parent = self.folder_in_front();
        self.new_document = Some(NewDocument::library_folder(&mut self.engine, parent));
        true
    }

    /// **The cards' previews, each maintenance pass**: take what has arrived,
    /// ask for what the folder in front has in view, and hand every folder
    /// page the previews it has. A folder coming to the front asks again, so
    /// a page edited elsewhere shows its new first screen. Nothing here waits.
    pub(super) fn maintain_library_previews(&mut self) -> bool {
        let mut changed = self.library_previews.poll();
        // A time arrived, or something was opened: the pages are fed again.
        let refeed = self.library_times.poll() | std::mem::take(&mut self.library_feed_stale);
        // **Times are asked for only while the page in front shows or
        // sorts by one**: a grid in its arranged order costs no request.
        let dated = match &self.tabs().active_tab().view {
            TabView::Library(page) if page.disk.is_none() => {
                let view = page.view();
                view.layout == LibraryLayout::List
                    || matches!(view.sort, LibrarySort::Modified | LibrarySort::Opened)
            }
            _ => false,
        };
        let front = match &self.tabs().active_tab().view {
            // An external folder's page is fed by `maintain_disk_previews`;
            // it is not Home coming to the front.
            TabView::Library(page) if page.disk.is_none() => {
                Some((page.folder, page.in_view().to_vec()))
            }
            _ => None,
        };
        if front.as_ref().map(|(folder, _)| *folder) != self.library_front {
            self.library_front = front.as_ref().map(|(folder, _)| *folder);
            self.library_previews.refresh();
            self.library_times.refresh();
        }
        if dated && let Some(workspace) = self.current_workspace() {
            self.library_times.want(workspace);
        }
        if refeed {
            changed |= self.refresh_library_pages();
        }
        if let Some((_, wanted)) = front {
            self.library_previews.want(&wanted);
        }
        let previews = &self.library_previews;
        for (_, group) in self.panes.iter_groups_mut() {
            for tab in group.tabs_mut().iter_mut() {
                if let TabView::Library(page) = &mut tab.view
                    && page.disk.is_none()
                {
                    changed |= page.set_previews(|id| previews.get(id));
                }
            }
        }
        changed
    }

    /// **A document link's hover card wants its page's first screen**
    /// (Steven, 2026-12-08): the same preview a Library card is drawn from,
    /// asked of the same fetcher, laid out as the same miniature, and handed
    /// to every page that asked. Nothing here waits or reads a page.
    pub(super) fn maintain_link_card_previews(&mut self) -> bool {
        let mut asked = Vec::new();
        for (_, group) in self.panes.iter_groups_mut() {
            for tab in group.tabs_mut().iter_mut() {
                let leaf = match &mut tab.view {
                    TabView::Leaf(leaf) => Some(leaf),
                    TabView::Tasks(tasks) => tasks.body_leaf_mut(),
                    _ => None,
                };
                if let Some(document) = leaf.and_then(|leaf| leaf.take_wants_page_preview()) {
                    asked.push(document);
                }
            }
        }
        for document in &asked {
            self.link_card_previews.wanted.insert(*document);
        }
        if !asked.is_empty() {
            self.library_previews.want(&asked);
        }
        // Lay out what has arrived since, for the pages asked about.
        let mut fresh = Vec::new();
        let wanted: Vec<_> = self.link_card_previews.wanted.iter().copied().collect();
        for document in wanted {
            let Some(preview) = self.library_previews.get(document) else {
                continue;
            };
            let current = self
                .link_card_previews
                .drawn
                .get(&document)
                .is_some_and(|(revision, _)| *revision == preview.revision);
            if current {
                continue;
            }
            let canvas = self.entries.as_ref().is_some_and(|entries| {
                entries
                    .iter()
                    .any(|e| e.id == document && e.kind == koru_core::explore::KIND_CANVAS)
            });
            let sheet_h = crate::library_page::miniature::sheet_h_for(
                koru_editor::draw::DOCUMENT_CARD_W,
                koru_editor::draw::DOCUMENT_CARD_PREVIEW_H,
            );
            let made = if canvas {
                crate::library_page::miniature::canvas(&mut self.engine, &preview, sheet_h)
            } else {
                Some(crate::library_page::miniature::page(
                    &mut self.engine,
                    &preview,
                    sheet_h,
                ))
            };
            let Some(made) = made else {
                continue;
            };
            let page = koru_editor::view_state::PagePreview {
                scene: made.scene.clone(),
                sheet_w: crate::library_page::miniature::SHEET_W,
                canvas,
            };
            self.link_card_previews
                .drawn
                .insert(document, (preview.revision.clone(), page));
            fresh.push(document);
        }
        // Every page asked about now, and every page holding an older one
        // of a page drawn again, gets the drawing.
        let mut changed = false;
        for (_, group) in self.panes.iter_groups_mut() {
            for tab in group.tabs_mut().iter_mut() {
                let leaf = match &mut tab.view {
                    TabView::Leaf(leaf) => Some(leaf),
                    TabView::Tasks(tasks) => tasks.body_leaf_mut(),
                    _ => None,
                };
                let Some(leaf) = leaf else {
                    continue;
                };
                for document in asked.iter().chain(fresh.iter()) {
                    if let Some((_, page)) = self.link_card_previews.drawn.get(document) {
                        changed |= leaf.set_page_preview(*document, page.clone());
                    }
                }
            }
        }
        changed
    }

    /// **The pictures the folder pages' cards show and nobody has asked the
    /// shell for yet** — each once per workspace; the shell keeps loading it
    /// from then on.
    pub(super) fn library_wanted_images(&mut self) -> Vec<String> {
        let workspace = self.current_workspace();
        let mut wanted = Vec::new();
        for (_, group) in self.panes.iter_groups() {
            for tab in group.tabs().iter() {
                if let TabView::Library(page) = &tab.view {
                    for hash in page.wanted_images() {
                        if self.library_images_asked.insert((workspace, hash.clone())) {
                            wanted.push(hash);
                        }
                    }
                }
            }
        }
        wanted
    }

    /// The Library `+` menu, hung under the button.
    pub(super) fn open_library_add_menu(&mut self, at: (f32, f32)) -> bool {
        let items = super::context_menu::library_add_items(self.explore.directory_tree.available);
        let mut menu = super::context_menu::ContextMenu::new(
            &mut self.engine,
            super::context_menu::MenuSubject::NewTab,
            at,
            items,
        );
        let enabled = self.enabled_items(&menu);
        menu.step(&enabled, 1);
        self.menu = Some(menu);
        true
    }

    /// *Document* from the Library `+`: a page inside the folder whose page
    /// is in front (Q6), else the ordinary new page.
    pub(super) fn new_document_here(&mut self) -> bool {
        match self.folder_in_front() {
            Some(parent) => self.ask_pane(PaneRequest::CreateDocumentIn {
                parent,
                title: String::new(),
            }),
            None => self.new_tab(),
        }
    }

    /// The folder page for `document`, already holding what the listing says
    /// is in it.
    pub(super) fn library_view(&self, document: DocumentId, root: NodeId) -> TabView {
        let mut page = LibraryPage::new(document, root);
        self.seat_library_view(&mut page);
        let (title, path, items) = self.folder_contents(Some(document));
        page.set_contents(self.library_root_label(), title, path, items);
        TabView::Library(Box::new(page))
    }

    /// [`library_view`](Self::library_view) for a tab coming back from the
    /// session file, when the workspace's own manifest says it is a folder.
    pub(super) fn restored_folder(
        &self,
        workspace: &Workspace,
        root: NodeId,
        document: DocumentId,
    ) -> Option<TabView> {
        let folder = match self.listed_entry(document) {
            Some(entry) => entry.kind == KIND_FOLDER,
            None => workspace
                .document_kind(document)
                .is_some_and(|kind| kind == KIND_FOLDER),
        };
        folder.then(|| self.library_view(document, root))
    }

    /// **Home** in a tab: the cards of the workspace's top level, under the
    /// workspace's name.
    pub(super) fn library_home_tab(&self) -> super::Tab {
        let mut page = LibraryPage::home();
        self.seat_library_view(&mut page);
        let (title, path, items) = self.folder_contents(None);
        page.set_contents(self.library_root_label(), title.clone(), path, items);
        let mut tab = super::Tab::welcome();
        tab.view = TabView::Library(Box::new(page));
        tab.label = title;
        tab
    }

    /// The first step of a folder page's path: the open workspace's name.
    /// **Show Home** — the Library heading and the Launcher's *Home* place:
    /// the Home tab already open, wherever it is, or a new one beside what is
    /// in front. `false` with no workspace: Home is a workspace's.
    pub(super) fn open_library_home(&mut self) -> bool {
        if self.current_workspace().is_none() {
            return false;
        }
        let found = self.panes.iter_groups().find_map(|(path, group)| {
            group
                .tabs()
                .iter()
                .position(|tab| matches!(&tab.view, TabView::Library(page) if page.is_home()))
                .map(|index| (path, index))
        });
        if let Some((path, index)) = found {
            self.panes.set_focus(path);
            self.select(index);
            return true;
        }
        let home = self.library_home_tab();
        self.tabs_mut().push(home);
        self.mark_tab_widths_stale();
        self.size_visible_groups();
        self.ensure_tab_visible(self.tabs().active());
        true
    }

    pub(super) fn library_root_label(&self) -> String {
        self.explore
            .current_workspace_name()
            .unwrap_or_default()
            .to_owned()
    }

    /// A folder's title, the folders above it (outermost first) and what it
    /// holds in the manifest's order, read off the listing.
    fn folder_contents(
        &self,
        folder: Option<DocumentId>,
    ) -> (String, Vec<(DocumentId, String)>, Vec<Item>) {
        let Some(entries) = self.entries.as_ref() else {
            let title = folder.map_or_else(|| self.library_root_label(), |_| String::new());
            let items = if folder.is_none() {
                self.home_disk_folders()
            } else {
                Vec::new()
            };
            return (title, Vec::new(), items);
        };
        let by_id: std::collections::HashMap<DocumentId, &ExploreEntry> =
            entries.iter().map(|e| (e.id, e)).collect();
        // Home's title is the workspace's name.
        let title = match folder {
            Some(folder) => by_id
                .get(&folder)
                .map(|e| e.title.clone())
                .unwrap_or_default(),
            None => self.library_root_label(),
        };
        let mut path = Vec::new();
        let mut above = folder
            .and_then(|folder| by_id.get(&folder))
            .and_then(|e| e.parent);
        // Bounded by the listing: a parent chain is data, and a cycle must
        // not hang the window.
        for _ in 0..entries.len() {
            let Some(id) = above else { break };
            let Some(entry) = by_id.get(&id) else { break };
            path.push((id, entry.title.clone()));
            above = entry.parent;
        }
        path.reverse();
        // What a tile and a sorted page need beyond the listing: how many
        // things each folder holds, when each item last changed — a
        // folder's being its newest descendant's — and when each was last
        // opened here. One pass over the listing; no request, no document.
        let workspace = self.current_workspace();
        let mut held: std::collections::HashMap<DocumentId, usize> =
            std::collections::HashMap::new();
        let mut newest: std::collections::HashMap<DocumentId, i64> =
            std::collections::HashMap::new();
        for entry in entries
            .iter()
            .filter(|e| e.trashed_at.is_none() && shown_in_a_folder(&e.kind).is_some())
        {
            if let Some(parent) = entry.parent {
                *held.entry(parent).or_default() += 1;
            }
            let Some(changed) = self.library_times.get(workspace, entry.id) else {
                continue;
            };
            let mut above = Some(entry.id);
            for _ in 0..MAX_FOLDER_DEPTH {
                let Some(id) = above else { break };
                match newest.get_mut(&id) {
                    // Everything above it was told of a change this new
                    // or newer by the walk that set it.
                    Some(known) if *known >= changed => break,
                    Some(known) => *known = changed,
                    None => {
                        newest.insert(id, changed);
                    }
                }
                above = by_id.get(&id).and_then(|e| e.parent);
            }
        }
        let opened: std::collections::HashMap<DocumentId, i64> =
            self.library_opened.iter().collect();
        let mut items: Vec<Item> = entries
            .iter()
            .filter(|e| e.parent == folder && e.trashed_at.is_none())
            .filter_map(|e| {
                let kind = shown_in_a_folder(&e.kind)?;
                let is_folder = kind == KIND_FOLDER;
                Some(Item {
                    id: e.id,
                    title: e.title.clone(),
                    kind,
                    mime: e.mime.clone(),
                    disk: None,
                    tint: if is_folder {
                        self.folder_tint(e.id)
                    } else {
                        FolderTint::PLAIN
                    },
                    count: is_folder.then(|| held.get(&e.id).copied().unwrap_or(0)),
                    changed_ms: if is_folder {
                        newest.get(&e.id).copied()
                    } else {
                        self.library_times.get(workspace, e.id)
                    },
                    // A folder is a place, not something opened (Q13).
                    opened_ms: (!is_folder).then(|| opened.get(&e.id).copied()).flatten(),
                })
            })
            .collect();
        if folder.is_none() {
            items.extend(self.home_disk_folders());
        }
        (title, path, items)
    }

    /// Make `page` look the way its folder is remembered: cards or rows,
    /// and its order. Answers whether anything drawn changed.
    pub(super) fn seat_library_view(&self, page: &mut LibraryPage) -> bool {
        let mut changed =
            page.set_can_map_folder(page.is_home() && self.explore.directory_tree.available);
        changed |= match library_place(page, self.current_workspace()) {
            Some(place) => page.set_view(self.library_views.get(&place), place.sorts()),
            None => false,
        };
        changed
    }

    /// **Every open folder page is handed its folder's remembered view**:
    /// after one was chosen, and when the session's were read. Two tabs on
    /// one folder change together. Answers whether anything drawn changed.
    pub(super) fn refresh_library_views(&mut self) -> bool {
        let workspace = self.current_workspace();
        let views = &self.library_views;
        let mut changed = false;
        for (_, group) in self.panes.iter_groups_mut() {
            for tab in group.tabs_mut().iter_mut() {
                if let TabView::Library(page) = &mut tab.view
                    && let Some(place) = library_place(page, workspace)
                {
                    changed |= page.set_view(views.get(&place), place.sorts());
                }
            }
        }
        changed
    }

    /// **Something was opened**: a page or a canvas came to the front, or
    /// a file was sent to its viewer or its app. The Library's *Last
    /// opened* sort reads this; it stays on this device. A folder is a
    /// place and is never recorded (PLAN.final Q13).
    pub(super) fn note_opened(&mut self, document: DocumentId) {
        if self.is_folder_document(document) {
            return;
        }
        self.library_opened
            .record(document, koru_workspace::open::now_ms());
        self.library_feed_stale = true;
    }

    /// **Every open folder page is handed the new listing** — its title, its
    /// path and its children — and answers whether it changed, so a push that
    /// moved nothing in a folder costs that folder nothing. Called from
    /// `set_entries`; answers whether anything drawn changed.
    pub(super) fn refresh_library_pages(&mut self) -> bool {
        let mut folders = Vec::new();
        for (_, group) in self.panes.iter_groups() {
            for tab in group.tabs().iter() {
                // An external folder's page is fed from its listing
                // (`refresh_disk_pages`), never from the manifest.
                if let TabView::Library(page) = &tab.view
                    && page.disk.is_none()
                {
                    folders.push(page.folder);
                }
            }
        }
        if folders.is_empty() {
            return false;
        }
        let contents: std::collections::HashMap<Option<DocumentId>, _> = folders
            .into_iter()
            .map(|folder| (folder, self.folder_contents(folder)))
            .collect();
        let root = self.library_root_label();
        let can_map = self.explore.directory_tree.available;
        let mut changed = false;
        for (_, group) in self.panes.iter_groups_mut() {
            for tab in group.tabs_mut().iter_mut() {
                if let TabView::Library(page) = &mut tab.view
                    && page.disk.is_none()
                    && let Some((title, path, items)) = contents.get(&page.folder).cloned()
                {
                    changed |= page.set_can_map_folder(page.is_home() && can_map);
                    changed |= page.set_contents(root.clone(), title, path, items);
                }
            }
        }
        changed
    }

    /// **Tabs built before the listing knew they were folders become folder
    /// pages when it does** — `adopt_canvas_kinds`'s rule for a folder. A tab
    /// opened before the listing that names the kind arrived was built as a
    /// page over the folder's title root; it keeps its place and only what it
    /// is looked at through changes. Called from `set_entries`.
    pub(super) fn adopt_folder_kinds(&mut self) {
        let Some(entries) = self.entries.as_ref() else {
            return;
        };
        let folders: std::collections::HashSet<DocumentId> = entries
            .iter()
            .filter(|entry| entry.kind == KIND_FOLDER)
            .map(|entry| entry.id)
            .collect();
        if folders.is_empty() {
            return;
        }
        let mut adopt = Vec::new();
        for (path, group) in self.panes.iter_groups() {
            for (index, tab) in group.tabs().iter().enumerate() {
                let Some(document) = tab.document.filter(|d| folders.contains(d)) else {
                    continue;
                };
                if tab.draft.is_some() || tab.whats_new.is_some() {
                    continue;
                }
                let TabView::Leaf(leaf) = &tab.view else {
                    continue;
                };
                if let Some(root) = View::document_root(leaf) {
                    adopt.push((path.clone(), index, document, root));
                }
            }
        }
        if adopt.is_empty() {
            return;
        }
        for (path, index, document, root) in adopt {
            let view = self.library_view(document, root);
            if let Some(tab) = self
                .panes
                .group_mut(&path)
                .and_then(|group| group.tabs_mut().get_mut(index))
            {
                tab.view = view;
                tab.invalidate_size();
            }
        }
        self.mark_tab_widths_stale();
    }

    /// **What a folder page's card asked for**, answered the way the Library
    /// row would: a page, a canvas or a folder opens in a tab, a file in its
    /// app. Drained with the Trash's and the canvas's asks.
    pub(super) fn drain_library_request(&mut self, ws: &WorkspaceDoc) -> bool {
        let (request, disk) = match &mut self.tabs_mut().active_mut().view {
            TabView::Library(page) => (page.take_request(), page.disk.clone()),
            _ => (None, None),
        };
        match request {
            // An external folder's cards and path, answered as its rows in
            // the tree are.
            // The header's two controls: the folder's view is remembered,
            // and every page showing the folder follows.
            Some(Request::View(choice)) => {
                let place = match &self.tabs().active_tab().view {
                    TabView::Library(page) => library_place(page, self.current_workspace()),
                    _ => None,
                };
                let Some(place) = place else {
                    return false;
                };
                self.library_views.set(place, choice);
                self.refresh_library_views();
                true
            }
            Some(Request::Open(Item {
                disk: Some(item), ..
            })) => self.open_disk_item(item),
            Some(Request::Menu(Item {
                disk: Some(item), ..
            })) => {
                self.open_directory_entry_menu(item.target, self.pointer);
                self.menu.is_some()
            }
            Some(Request::OpenFolder(folder)) if disk.is_some() => {
                self.open_disk_crumb(disk.as_ref().expect("checked"), folder)
            }
            Some(Request::Open(item)) if item.kind == KIND_FILE => {
                self.ask_pane(PaneRequest::OpenFile(item.id))
            }
            Some(Request::Open(item)) => {
                self.open_from_explore(ws, NodeId::from_uuid(item.id.as_uuid()))
            }
            Some(Request::OpenFolder(folder)) => {
                self.open_from_explore(ws, NodeId::from_uuid(folder.as_uuid()))
            }
            // The page's empty space: the shown folder's own menu, as its
            // row in the tree has it; Home's is the tree's empty space's.
            Some(Request::FolderMenu) => {
                let folder = match &self.tabs().active_tab().view {
                    TabView::Library(page) => page.folder,
                    _ => None,
                };
                if let Some(target) = disk {
                    self.open_directory_entry_menu(target, self.pointer);
                    self.menu.is_some()
                } else if let Some(folder) = folder {
                    let node = NodeId::from_uuid(folder.as_uuid());
                    self.open_node_menu(vec![node], self.pointer, false)
                } else {
                    self.open_library_menu(self.pointer)
                }
            }
            // The row's own menu, built the way the tree builds it, so a
            // card and its row can never offer different things.
            Some(Request::Menu(item)) => {
                let node = NodeId::from_uuid(item.id.as_uuid());
                let opened = self.open_node_menu(vec![node], self.pointer, false);
                self.card_menu = opened;
                opened
            }
            Some(Request::CreateDocument) => {
                if let Some(target) = disk {
                    self.start_directory_entry_prompt(
                        target,
                        super::directory_mutations::EntryAction::NewFile,
                    );
                    true
                } else {
                    self.new_document_here()
                }
            }
            Some(Request::CreateFolder) => {
                if let Some(target) = disk {
                    self.start_directory_entry_prompt(
                        target,
                        super::directory_mutations::EntryAction::NewFolder,
                    );
                    true
                } else {
                    self.new_folder()
                }
            }
            Some(Request::MapDriveFolder) => {
                self.directory_action(crate::panes::directory_tree::Action::Add)
            }
            Some(Request::Import { at }) => {
                let rect = self.focused_view_rect();
                self.open_import_menu_at((rect.x + at.0, rect.y + at.1))
            }
            None => false,
        }
    }
}

#[cfg(test)]
mod tests;
