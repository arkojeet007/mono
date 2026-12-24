// SPDX-License-Identifier: MPL-2.0

//! **An external folder behind the Library's grid** (Library PLAN.final rung
//! 6; the user, 2026-12-20: "External folders should also have previews").
//!
//! A folder on disk opens as the page a Koru folder opens as
//! ([`LibraryPage`]): its files and folders as cards, fed from the folder's
//! listing the way a Koru folder's page is fed from the manifest. This file
//! is the window's half — which listing a page waits on, what its cards are,
//! what a press on one means, and where Back finds the page again.
//!
//! Nothing here reads the disk. A listing is asked of the gateway on the
//! directory worker, as the tree's are; a card's preview is read on the
//! previews worker ([`super::super::library::DiskPreviews`]).

use super::*;
use crate::library_page::{DiskItem, DiskPreview, Item, LibraryPage};
use koru_api_client::directory_roots::MAX_TEXT_BYTES;
use koru_core::DocumentId;
use koru_core::explore::{KIND_FILE, KIND_FOLDER};

/// **A disk entry's presentation identity as a card**: its row's in the tree
/// ([`ExploreView::external_node`](crate::panes::explore::ExploreView)),
/// so a card and its row are one thing to the keyboard and to a reader.
/// Never a document, and never stored.
pub(in crate::mainview) fn disk_item_id(target: &DirectoryTarget) -> DocumentId {
    DocumentId::from_uuid(crate::panes::explore::ExploreView::external_node(target).as_uuid())
}

/// Whether a file named `name` is a picture a card shows as a thumbnail.
fn is_picture(name: &str) -> bool {
    const PICTURES: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "bmp"];
    extension_in(name, PICTURES)
}

/// Whether a text file named `name` is read as Markdown.
fn is_markdown(name: &str) -> bool {
    extension_in(name, &["md", "markdown", "mdown", "mkd"])
}

fn extension_in(name: &str, extensions: &[&str]) -> bool {
    Path::new(name)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extensions
                .iter()
                .any(|known| extension.eq_ignore_ascii_case(known))
        })
}

/// What a disk folder's page is fed: its name, the folders above it, and —
/// once its listing is known — what it holds.
struct Feed {
    title: String,
    path: Vec<(DocumentId, String)>,
    items: Option<Vec<Item>>,
    /// Nothing more is coming: the listing arrived, or the folder cannot be
    /// reached. An empty page may say it is empty.
    settled: bool,
}

impl MainView {
    /// What the listings know of `item`: its kind, and whether it can be
    /// reached. Its row in the tree answers when it has one; a card of a
    /// folder the tree has shut is answered from the folder's listing.
    pub(in crate::mainview) fn directory_entry_state(
        &self,
        item: &DirectoryTarget,
    ) -> Option<(DirectoryEntryKind, bool)> {
        if let Some(row) = self
            .explore
            .directory_tree
            .rows
            .iter()
            .find(|row| &row.target == item)
        {
            return Some((row.kind, row.available));
        }
        if let Some(found) = self
            .directory_ui
            .listings
            .iter()
            .filter(|(folder, _)| folder.root == item.root)
            .find_map(|(folder, listing)| {
                let entry = listing
                    .entries
                    .iter()
                    .find(|entry| entry.relative == item.relative)?;
                Some((
                    entry.kind,
                    entry.locally_available
                        && self.directory_root_active(folder.root)
                        && !self.directory_ui.unavailable.contains(folder),
                ))
            })
        {
            return Some(found);
        }
        // An attached root folder itself (shown on Home) has an empty relative
        // path and may be pressed while the sidebar tree is shut.
        item.relative
            .to_path_buf()
            .is_ok_and(|path| path.as_os_str().is_empty())
            .then(|| {
                (
                    DirectoryEntryKind::Directory,
                    self.directory_root_active(item.root),
                )
            })
    }

    /// **Attached drive folders at the workspace root**, as folder tiles for
    /// Home: each active directory root in the current workspace wears its
    /// blue folder tint and opens its disk folder page on click.
    pub(in crate::mainview) fn home_disk_folders(&self) -> Vec<Item> {
        let (Some(workspace), Some(snapshot)) =
            (self.current_workspace(), &self.directory_ui.snapshot)
        else {
            return Vec::new();
        };
        let tint = koru_draw::pill::FolderTint::of(Some(
            crate::panes::directory_tree::EXTERNAL_FOLDER_ACCENT,
        ));
        snapshot
            .roots
            .iter()
            .filter(|state| {
                state.status == DirectoryRootStatus::Active
                    && app_id(state.root.workspace) == workspace
            })
            .filter_map(|state| {
                let folder = target(state.root.id, Path::new(""));
                let title = self.directory_root_name(state.root.id)?;
                let count = self
                    .directory_ui
                    .listings
                    .iter()
                    .find(|(key, _)| key == &folder)
                    .map(|(_, listing)| listing.entries.len());
                Some(Item {
                    id: disk_item_id(&folder),
                    title,
                    kind: KIND_FOLDER,
                    mime: None,
                    disk: Some(DiskItem {
                        target: folder,
                        opens_here: false,
                        preview: DiskPreview::Icon,
                        bytes: 0,
                        markdown: false,
                    }),
                    tint,
                    count,
                    changed_ms: None,
                    opened_ms: None,
                })
            })
            .collect()
    }

    /// Whether attached folder `root` belongs to the workspace in front and
    /// can be reached.
    pub(in crate::mainview) fn directory_root_active(&self, root: DirectoryRootId) -> bool {
        let current = self.current_workspace();
        self.directory_ui.snapshot.as_ref().is_some_and(|snapshot| {
            snapshot.roots.iter().any(|state| {
                state.root.id == root
                    && state.status == DirectoryRootStatus::Active
                    && Some(app_id(state.root.workspace)) == current
            })
        })
    }

    /// The folders above `folder`, the attached folder first, each with its
    /// name; then `folder`'s own name.
    fn disk_folder_path(
        &self,
        folder: &DirectoryTarget,
    ) -> (Vec<(DirectoryTarget, String)>, String) {
        let root_name = self.directory_root_name(folder.root).unwrap_or_default();
        let relative = folder.relative.to_path_buf().unwrap_or_default();
        let mut above = Vec::new();
        let mut title = root_name.clone();
        let mut walked = PathBuf::new();
        for component in relative.components() {
            // The folder walked so far is above the one this component names.
            above.push((target(folder.root, &walked), title));
            walked.push(component);
            title = component.as_os_str().to_string_lossy().into_owned();
        }
        (above, title)
    }

    fn disk_folder_feed(&self, folder: &DirectoryTarget) -> Feed {
        let (above, title) = self.disk_folder_path(folder);
        let path = above
            .into_iter()
            .map(|(target, name)| (disk_item_id(&target), name))
            .collect();
        let listing = self
            .directory_ui
            .listings
            .iter()
            .find(|(key, _)| key == folder)
            .map(|(_, listing)| listing);
        // The attached folder, in whichever workspace it is: a page left
        // open across a workspace switch is still that folder's.
        let attached = self.directory_ui.snapshot.as_ref().map(|snapshot| {
            snapshot.roots.iter().any(|state| {
                state.root.id == folder.root && state.status == DirectoryRootStatus::Active
            })
        });
        // A folder that is gone, or whose attached folder is, holds nothing
        // a card could open. One still being read — or whose workspace is
        // not the one in front — keeps what it showed.
        let gone = attached == Some(false) || self.directory_ui.unavailable.contains(folder);
        let items = match listing {
            _ if gone => Some(Vec::new()),
            Some(listing) => Some(
                listing
                    .entries
                    .iter()
                    .map(|entry| {
                        let mut item = disk_item(folder.root, entry);
                        // A folder's tile says how many things it holds
                        // once its own listing is known — when the tree
                        // or a page has read it. Nothing is read for it.
                        if let Some(disk) = &item.disk
                            && item.kind == KIND_FOLDER
                        {
                            item.count = self
                                .directory_ui
                                .listings
                                .iter()
                                .find(|(key, _)| key == &disk.target)
                                .map(|(_, inside)| inside.entries.len());
                        }
                        item
                    })
                    .collect(),
            ),
            None => None,
        };
        Feed {
            title,
            path,
            settled: items.is_some(),
            items,
        }
    }

    /// The key Back finds `folder`'s page by: its place in a list this
    /// window keeps, so a stop in the history stays a small value.
    fn disk_place(&mut self, folder: &DirectoryTarget) -> u32 {
        let at = match self.disk_places.iter().position(|known| known == folder) {
            Some(at) => at,
            None => {
                self.disk_places.push(folder.clone());
                self.disk_places.len() - 1
            }
        };
        u32::try_from(at).unwrap_or(u32::MAX)
    }

    /// The folder Back's key `place` names, if this window made it.
    pub(in crate::mainview) fn disk_place_target(&self, place: u32) -> Option<DirectoryTarget> {
        self.disk_places.get(usize::try_from(place).ok()?).cloned()
    }

    /// The page for the folder at `folder` on disk and its tab's label,
    /// already holding what its listing says, if that is known.
    fn disk_folder_view(&mut self, folder: &DirectoryTarget) -> (TabView, String) {
        let place = self.disk_place(folder);
        let mut page = LibraryPage::disk(folder.clone(), place);
        self.seat_library_view(&mut page);
        let feed = self.disk_folder_feed(folder);
        page.set_contents(
            self.library_root_label(),
            feed.title.clone(),
            feed.path,
            feed.items.unwrap_or_default(),
        );
        if feed.settled {
            page.set_listed();
        }
        self.disk_pages_fresh = true;
        (TabView::Library(Box::new(page)), feed.title)
    }

    /// The folders on disk an open page shows, each once.
    fn disk_page_targets(&self) -> Vec<DirectoryTarget> {
        let mut targets = Vec::new();
        for (_, group) in self.panes.iter_groups() {
            for tab in group.tabs().iter() {
                if let TabView::Library(page) = &tab.view
                    && let Some(folder) = &page.disk
                    && !targets.contains(folder)
                {
                    targets.push(folder.clone());
                }
            }
        }
        targets
    }

    /// **A click on an external folder — its row, or its card** (the user,
    /// 2026-12-20): its page opens, and its row opens in the tree as a Koru
    /// folder's does. The row's chevron alone opens and shuts it.
    pub(in crate::mainview) fn open_disk_folder(&mut self, folder: DirectoryTarget) -> bool {
        if !self.directory_ui.expanded.contains(&folder) {
            self.directory_action(Action::Toggle(folder.clone()));
        }
        self.show_disk_folder(folder)
    }

    /// **What `@` offers of the folders kept on disk**: every attached
    /// folder of the workspace in front that can be reached, and every
    /// folder inside one that a listing already on hand names — an open
    /// row's, or an open page's (the user, 2026-12-20: "Attached + shown in
    /// sidebar"). Nothing is read from disk for it, and it is worked out
    /// where the tree is, not while the picker is open.
    ///
    /// Each folder keeps the id it was first offered under for as long as
    /// the window lives, so a choice made as the tree changes is still a
    /// choice of that folder.
    pub(in crate::mainview) fn refresh_folder_mention_offer(&mut self) {
        /// More than a person scans; a bound on what the picker filters.
        const MOST: usize = 256;
        let mut found: Vec<(DirectoryTarget, String)> = Vec::new();
        if let (Some(workspace), Some(snapshot)) =
            (self.current_workspace(), &self.directory_ui.snapshot)
        {
            for state in snapshot.roots.iter().filter(|state| {
                state.status == DirectoryRootStatus::Active
                    && app_id(state.root.workspace) == workspace
            }) {
                if let Some(name) = self.directory_root_name(state.root.id) {
                    found.push((target(state.root.id, Path::new("")), name));
                }
            }
            let roots: Vec<DirectoryRootId> = found.iter().map(|(folder, _)| folder.root).collect();
            'listings: for (folder, listing) in &self.directory_ui.listings {
                if !roots.contains(&folder.root) {
                    continue;
                }
                for entry in &listing.entries {
                    if found.len() >= MOST {
                        break 'listings;
                    }
                    if entry.kind == DirectoryEntryKind::Directory {
                        found.push((
                            DirectoryTarget {
                                root: folder.root,
                                relative: entry.relative.clone(),
                            },
                            entry.name.clone(),
                        ));
                    }
                }
            }
        }
        let kind = label(koru_i18n::Key::DirectoryMentionKind);
        let tint = koru_draw::pill::FolderTint::of(Some(
            crate::panes::directory_tree::EXTERNAL_FOLDER_ACCENT,
        ));
        let files = &mut self.directory_files;
        let mut offer = std::collections::HashMap::with_capacity(found.len());
        let mut choices = Vec::with_capacity(found.len());
        for (folder, name) in found {
            if offer.contains_key(&folder) {
                continue;
            }
            let id = files
                .mentions
                .id_of(&folder)
                .or_else(|| files.mention_offer.get(&folder).copied())
                .unwrap_or_else(uuid::Uuid::new_v4);
            choices.push(koru_editor::components::entity_picker::ExtraChoice {
                id: id.to_string(),
                title: name,
                note: None,
                face: None,
                folder: Some(koru_editor::components::entity_picker::ExtraFolder {
                    role: koru_core::attributes::ROLE_DIRECTORY_FOLDER.into(),
                    label: kind.into(),
                    tint,
                }),
            });
            offer.insert(folder, id);
        }
        files.mention_offer = offer;
        files.mention_choices = choices;
    }

    /// **The folders kept on disk, as a section of the `@` picker** beside
    /// the window's Bots, chats, projects and terminals. Listed once a name
    /// is typed and never with nothing typed, so opening the picker does not
    /// put a disk's folders above the pages. `None` while there is none to
    /// offer. Each row says what it is and wears its own color
    /// ([`ExtraFolder`](koru_editor::components::entity_picker::ExtraFolder)).
    pub(in crate::mainview) fn folder_picker_section(
        &self,
    ) -> Option<koru_editor::components::entity_picker::ExtraSection> {
        let choices = &self.directory_files.mention_choices;
        (!choices.is_empty()).then(|| koru_editor::components::entity_picker::ExtraSection {
            role: koru_core::attributes::ROLE_DIRECTORY_FOLDER.into(),
            icon: Some(koru_draw::icons::FOLDER),
            choices: choices.clone(),
            show_when_empty: false,
            ..Default::default()
        })
    }

    /// **Keep what the folder pills just made name.** A pill records an id
    /// and the folder's name; which folder the id is stays on this device,
    /// and is kept only for a mention that was made. `true` when one was.
    pub(in crate::mainview) fn keep_folder_mentions(&mut self) -> bool {
        let made = self
            .active_editing_leaf()
            .map(|leaf| leaf.take_committed_mentions())
            .unwrap_or_default();
        let mut kept = false;
        for mention in made {
            if mention.role != koru_core::attributes::ROLE_DIRECTORY_FOLDER {
                continue;
            }
            let Ok(id) = uuid::Uuid::parse_str(&mention.id) else {
                continue;
            };
            let folder = self
                .directory_files
                .mention_offer
                .iter()
                .find_map(|(folder, offered)| (*offered == id).then(|| folder.clone()));
            if let Some(folder) = folder {
                kept |= self.directory_files.mentions.record(id, folder);
            }
        }
        if kept {
            self.refresh_entity_folders();
        }
        kept
    }

    /// Drain a click or an Enter on a pill for a folder kept on disk: show
    /// the folder's page, or say the folder cannot be reached from here —
    /// the mention was made on another device, or its attached folder is no
    /// longer part of the workspace in front.
    pub(in crate::mainview) fn drain_directory_pill_open(&mut self) -> bool {
        let Some((id, _where)) = self
            .active_editing_leaf()
            .and_then(|leaf| leaf.take_wants_directory_open())
        else {
            return false;
        };
        let folder = uuid::Uuid::parse_str(&id)
            .ok()
            .and_then(|id| self.directory_files.mentions.get(id).cloned());
        match folder {
            Some(folder) if self.directory_root_active(folder.root) => {
                self.open_disk_folder(folder)
            }
            _ => self.show_notice(label(koru_i18n::Key::DirectoryUnavailable).into()),
        }
    }

    /// Show `folder`'s page: the tab already on it, else the tab in front
    /// when that holds nothing it would lose, else a new tab. Back returns
    /// to what the tab showed before.
    pub(in crate::mainview) fn show_disk_folder(&mut self, folder: DirectoryTarget) -> bool {
        // Shown on purpose: what it holds is read again, so the page is as
        // fresh as a row just opened.
        self.request_disk_listing(&folder);
        let existing = self.panes.iter_groups().find_map(|(path, group)| {
            group
                .tabs()
                .iter()
                .position(|tab| {
                    matches!(&tab.view, TabView::Library(page) if page.disk.as_ref() == Some(&folder))
                })
                .map(|index| (path, index))
        });
        if let Some((path, index)) = existing {
            if &path != self.panes.focused_path() || index != self.tabs().active() {
                self.record_jump();
            }
            self.panes.set_focus(path);
            self.select(index);
            return true;
        }
        self.record_jump();
        let (view, label) = self.disk_folder_view(&folder);
        let active = self.tabs().active_tab();
        let id = active.id;
        let replaceable = !active.is_pinned()
            && (active.is_reusable()
                || active
                    .notepad_view()
                    .is_some_and(|view| !view.requires_close_guard()));
        if replaceable {
            // The file this tab showed, if any, is gone: nothing still on
            // its way for it may reach the page that replaces it.
            self.forget_file_tab(id);
            let tab = self.tabs_mut().active_mut();
            tab.view = view;
            tab.label = label;
            tab.document = None;
            tab.invalidate_size();
            self.mark_tab_widths_stale();
            self.slides_mut().clear();
            self.relayout();
        } else {
            let mut tab = Tab::welcome();
            tab.view = view;
            tab.label = label;
            self.tabs_mut().push(tab);
            self.slides_mut().clear();
            self.relayout();
            self.select(self.tabs().len() - 1);
        }
        true
    }

    /// **A restored tab turned out to name a folder**: the tab becomes the
    /// folder's page, where it stands.
    pub(in crate::mainview) fn become_disk_folder(&mut self, tab: u64, folder: DirectoryTarget) {
        let (view, label) = self.disk_folder_view(&folder);
        self.forget_file_tab(tab);
        for (_, group) in self.panes.iter_groups_mut() {
            if let Some(tab) = group.tabs_mut().iter_mut().find(|t| t.id == tab) {
                tab.view = view;
                tab.label = label;
                tab.document = None;
                tab.invalidate_size();
                break;
            }
        }
        self.mark_tab_widths_stale();
        self.slides_mut().clear();
        self.relayout();
    }

    /// A folder's listing read for a tab that was restored over it: kept as
    /// any listing is, so the page it becomes has its cards at once.
    pub(in crate::mainview) fn adopt_disk_listing(
        &mut self,
        folder: &DirectoryTarget,
        listing: DirectoryListing,
    ) {
        self.directory_ui.listings.retain(|(key, _)| key != folder);
        self.directory_ui.unavailable.retain(|key| key != folder);
        self.directory_ui.listings.push((folder.clone(), listing));
    }

    /// What a card of an external folder's page opens: a folder its page, a
    /// text file here as its row does, anything else in its own app. The
    /// tree is left as the person set it: a card opens no row.
    pub(in crate::mainview) fn open_disk_item(&mut self, item: DiskItem) -> bool {
        match self.directory_entry_state(&item.target) {
            Some((DirectoryEntryKind::Directory, true)) => self.show_disk_folder(item.target),
            Some((DirectoryEntryKind::Directory, false)) | None => false,
            Some((DirectoryEntryKind::File, true)) if item.opens_here => {
                self.directory_action(Action::OpenHere(item.target))
            }
            Some(_) => self.directory_action(Action::OpenInApp(item.target)),
        }
    }

    /// A step of an external folder page's path was pressed: the folder
    /// above `folder` that `crumb` names.
    pub(in crate::mainview) fn open_disk_crumb(
        &mut self,
        folder: &DirectoryTarget,
        crumb: DocumentId,
    ) -> bool {
        let (above, _) = self.disk_folder_path(folder);
        match above
            .into_iter()
            .find(|(target, _)| disk_item_id(target) == crumb)
        {
            Some((target, _)) => self.show_disk_folder(target),
            None => false,
        }
    }

    /// **Every open external-folder page is handed what its listing says** —
    /// its name, its path and its cards — whenever the listings move. A page
    /// whose listing has not arrived keeps what it showed. Answers whether
    /// anything drawn changed.
    pub(in crate::mainview) fn refresh_disk_pages(&mut self) -> bool {
        let targets = self.disk_page_targets();
        if targets.is_empty() {
            return false;
        }
        let feeds: Vec<(DirectoryTarget, Feed)> = targets
            .into_iter()
            .map(|folder| {
                let feed = self.disk_folder_feed(&folder);
                (folder, feed)
            })
            .collect();
        let root = self.library_root_label();
        let mut changed = false;
        let mut relabelled = false;
        for (_, group) in self.panes.iter_groups_mut() {
            for tab in group.tabs_mut().iter_mut() {
                let TabView::Library(page) = &mut tab.view else {
                    continue;
                };
                let Some((_, feed)) = feeds
                    .iter()
                    .find(|(folder, _)| page.disk.as_ref() == Some(folder))
                else {
                    continue;
                };
                let items = match &feed.items {
                    Some(items) => items.clone(),
                    None => page.items().to_vec(),
                };
                changed |=
                    page.set_contents(root.clone(), feed.title.clone(), feed.path.clone(), items);
                if feed.settled {
                    changed |= page.set_listed();
                }
                if tab.label != feed.title {
                    tab.label = feed.title.clone();
                    tab.invalidate_size();
                    relabelled = true;
                }
            }
        }
        if relabelled {
            self.mark_tab_widths_stale();
        }
        self.disk_pages_fresh |= changed;
        changed || relabelled
    }

    /// Ask for `folder`'s listing, unless it is already on its way or the
    /// folder is not one this workspace can read. Nothing below the folder
    /// is read.
    fn request_disk_listing(&mut self, folder: &DirectoryTarget) {
        let pending = self.directory_ui.jobs.iter().any(
            |job| matches!(&job.ticket.kind, RequestKind::Listing(pending) if pending == folder),
        );
        if pending
            || self.directory_ui.supported != Some(true)
            || !self.directory_root_active(folder.root)
        {
            return;
        }
        let folder = folder.clone();
        self.directory_ui
            .work(RequestKind::Listing(folder.clone()), move |client| {
                listing(&client, folder)
            });
    }

    /// **`gone` is no longer on disk** — removed or moved outside Koru, or
    /// sent to the Recycle Bin from its menu. Nothing goes on showing it: its
    /// row and the rows inside it leave the tree, and a page over it, or over
    /// a folder inside it, moves up to the folder that held it, as a file
    /// manager's window does. Nothing is said: this is not a failure.
    pub(in crate::mainview) fn disk_entry_gone(&mut self, gone: &DirectoryTarget) {
        let within = |item: &DirectoryTarget| {
            koru_workspace_host::directory_roots::rename::remap(item, gone, gone, true).is_some()
        };
        let Some(above) = gone
            .relative
            .to_path_buf()
            .ok()
            .and_then(|path| path.parent().map(|parent| target(gone.root, parent)))
        else {
            return;
        };
        self.directory_ui.expanded.retain(|item| !within(item));
        self.directory_ui.listings.retain(|(item, _)| !within(item));
        self.directory_ui.unavailable.retain(|item| !within(item));
        // Its row goes now, not when the folder above is next read.
        if let Some((_, listing)) = self
            .directory_ui
            .listings
            .iter_mut()
            .find(|(folder, _)| folder == &above)
        {
            listing
                .entries
                .retain(|entry| entry.relative != gone.relative);
        }
        let mut pages = Vec::new();
        for (_, group) in self.panes.iter_groups() {
            for tab in group.tabs().iter() {
                if matches!(&tab.view, TabView::Library(page)
                    if page.disk.as_ref().is_some_and(&within))
                {
                    pages.push(tab.id);
                }
            }
        }
        for tab in pages {
            self.become_disk_folder(tab, above.clone());
        }
        // What the folder above holds now is read again: the truth is the
        // disk's, not this subtraction.
        self.directory_ui.refresh_requested.set(true);
    }

    /// **An open page asks for its folder's listing**, as an open row in the
    /// tree does: once, until it is known or the folder cannot be reached.
    pub(super) fn ensure_disk_listings(&mut self) {
        for folder in self.disk_page_targets() {
            let known = self
                .directory_ui
                .listings
                .iter()
                .any(|(key, _)| key == &folder)
                || self.directory_ui.unavailable.contains(&folder);
            if !known {
                self.request_disk_listing(&folder);
            }
        }
    }

    /// The listings a refresh reads again: every open row's, and every open
    /// page's. A page over a folder that could not be read is not asked
    /// about again on its own — each failure says so in a dialog — but when
    /// it is shown again ([`show_disk_folder`](Self::show_disk_folder)).
    pub(super) fn listed_targets(&self) -> Vec<DirectoryTarget> {
        let mut targets = self.directory_ui.expanded.clone();
        for folder in self.disk_page_targets() {
            if !targets.contains(&folder) && !self.directory_ui.unavailable.contains(&folder) {
                targets.push(folder);
            }
        }
        targets
    }

    /// An entry was renamed or moved on disk: a page over it, or over a
    /// folder inside it, follows it to where it now is.
    pub(super) fn remap_disk_pages(
        &mut self,
        source: &DirectoryTarget,
        destination: &DirectoryTarget,
        subtree: bool,
    ) {
        let mut moved = Vec::new();
        for (_, group) in self.panes.iter_groups_mut() {
            for tab in group.tabs_mut().iter_mut() {
                if let TabView::Library(page) = &mut tab.view
                    && let Some(folder) = &page.disk
                    && let Some(mapped) = koru_workspace_host::directory_roots::rename::remap(
                        folder,
                        source,
                        destination,
                        subtree,
                    )
                {
                    page.disk = Some(mapped.clone());
                    moved.push((tab.id, mapped));
                }
            }
        }
        // Back names a page by its folder: the page keeps a key for where
        // it is now.
        for (id, folder) in moved {
            let place = self.disk_place(&folder);
            for (_, group) in self.panes.iter_groups_mut() {
                if let Some(tab) = group.tabs_mut().iter_mut().find(|tab| tab.id == id)
                    && let TabView::Library(page) = &mut tab.view
                {
                    page.disk_place = Some(place);
                }
            }
        }
    }

    /// **The cards' previews, each maintenance pass**: take what has been
    /// read, ask for what the external folder in front has in view, and hand
    /// every such page what there is. A folder coming to the front asks
    /// again, so a file edited since shows its new first lines. Nothing here
    /// waits.
    pub(in crate::mainview) fn maintain_disk_previews(&mut self) -> bool {
        let mut changed = self.disk_previews.poll();
        let front = match &self.tabs().active_tab().view {
            TabView::Library(page) => page
                .disk
                .clone()
                .map(|folder| (folder, page.disk_in_view().to_vec())),
            _ => None,
        };
        if front.as_ref().map(|(folder, _)| folder) != self.disk_front.as_ref() {
            self.disk_front = front.as_ref().map(|(folder, _)| folder.clone());
            self.disk_previews.refresh();
        }
        if let Some((_, wanted)) = front {
            self.disk_previews.want(&wanted);
        }
        // Handed out when something was read, or a page has cards it was
        // never given previews for — not on every pass.
        if !changed && !std::mem::take(&mut self.disk_pages_fresh) {
            return false;
        }
        self.disk_pages_fresh = false;
        let previews = &self.disk_previews;
        for (_, group) in self.panes.iter_groups_mut() {
            for tab in group.tabs_mut().iter_mut() {
                if let TabView::Library(page) = &mut tab.view
                    && page.disk.is_some()
                {
                    changed |= page.set_previews(|id| previews.text(id));
                    changed |= page.set_thumbnails(|id| previews.thumbnail(id));
                }
            }
        }
        changed
    }
}

/// One entry of an attached folder as a card: a folder, or a file with what
/// its card may show.
fn disk_item(
    root: DirectoryRootId,
    entry: &koru_api_client::directory_roots::DirectoryEntry,
) -> Item {
    let target = DirectoryTarget {
        root,
        relative: entry.relative.clone(),
    };
    let file = entry.kind == DirectoryEntryKind::File;
    let here = entry.locally_available;
    let text = file && crate::panes::directory_tree::opens_as_text(&entry.name);
    // A file not on this device is never read for a card: reading it would
    // fetch it.
    let preview = if !file || !here || entry.bytes == 0 {
        DiskPreview::Icon
    } else if text && entry.bytes <= MAX_TEXT_BYTES as u64 {
        DiskPreview::Text
    } else if is_picture(&entry.name) && entry.bytes <= crate::mainview::library::MAX_PICTURE_BYTES
    {
        DiskPreview::Picture
    } else {
        DiskPreview::Icon
    };
    let folder = entry.kind == DirectoryEntryKind::Directory;
    Item {
        id: disk_item_id(&target),
        title: entry.name.clone(),
        kind: if folder { KIND_FOLDER } else { KIND_FILE },
        mime: None,
        // A folder kept on disk wears the one color every such folder
        // wears, in the tree and in a mention.
        tint: if folder {
            koru_draw::pill::FolderTint::of(Some(
                crate::panes::directory_tree::EXTERNAL_FOLDER_ACCENT,
            ))
        } else {
            koru_draw::pill::FolderTint::PLAIN
        },
        count: None,
        changed_ms: entry.modified_ms,
        // What is on disk is opened by other apps too: Koru does not
        // claim to know when.
        opened_ms: None,
        disk: Some(DiskItem {
            target,
            opens_here: here && text,
            preview,
            bytes: entry.bytes,
            markdown: is_markdown(&entry.name),
        }),
    }
}

#[cfg(test)]
mod tests;
