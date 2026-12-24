// SPDX-License-Identifier: MPL-2.0

//! First-party local-root UI. Every gateway call runs on a worker; the window
//! only receives immutable results and keeps typed local targets.
use super::*;
use crate::panes::directory_tree::{Action, Row};
use koru_api_client::directory_roots::{
    AttachDirectory, DirectoryEntryKind, DirectoryListing, DirectoryMcpAccess, DirectoryPath,
    DirectoryRoot, DirectoryRootId, DirectoryRootState, DirectoryRootStatus,
    DirectoryRootsSnapshot, DirectoryTarget, READ_SCOPE, ResolveDirectory, ResolvedDirectory,
    WRITE_SCOPE,
};
use koru_ui::menu::{Menu, MenuItem};
use koru_workspace_host::ErrorReport;
use std::{
    borrow::Cow,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver},
    time::Duration,
};
use winit::keyboard::NamedKey;

mod accessibility;
mod generation;
mod pages;
use generation::{Generations, Kind as RequestKind, Ticket};

fn label(key: koru_i18n::Key) -> &'static str {
    koru_i18n::t(crate::format::lang(), key)
}
fn target(root: DirectoryRootId, relative: &Path) -> DirectoryTarget {
    DirectoryTarget {
        root,
        relative: DirectoryPath::from_path(relative),
    }
}
fn app_id(id: koru_store_core::ids::WorkspaceId) -> WorkspaceId {
    WorkspaceId::from_uuid(id.as_uuid())
}
/// **What `folder` holds, asked of the gateway.** A folder inside an attached
/// one that is no longer on disk is an answer of its own, not a failure
/// (the user, 2026-12-20: "I deleted from the file explorer, that's ok,
/// shouldn't be such a big error message"): somebody removed or moved it
/// outside Koru, and all there is to do is stop showing it. The attached
/// folder itself going missing is still reported.
fn listing(client: &koru_api_client::Client, folder: DirectoryTarget) -> Result<Answer, String> {
    use koru_api_client::directory_roots::PublicError;
    match client.directory_roots().entries(&folder) {
        Ok(listing) => Ok(Answer::Listing(folder, listing)),
        Err(PublicError::Failure(failure))
            if failure.code == "not_found"
                && folder
                    .relative
                    .to_path_buf()
                    .is_ok_and(|path| !path.as_os_str().is_empty()) =>
        {
            Ok(Answer::Gone(folder))
        }
        Err(error) => Err(error.to_string()),
    }
}
fn store_id(id: WorkspaceId) -> koru_store_core::ids::WorkspaceId {
    koru_store_core::ids::WorkspaceId::from_uuid(id.as_uuid())
}

fn resolved_owner(
    client: &koru_api_client::Client,
    resolved: &ResolvedDirectory,
) -> Result<Option<koru_core::ProfileId>, String> {
    let Some(binding) = &resolved.binding else {
        return Ok(None);
    };
    let rows = client.catalog().workspaces().map_err(|e| e.to_string())?;
    let row = rows
        .iter()
        .find(|row| row.id == binding.root.workspace)
        .ok_or_else(|| label(koru_i18n::Key::DirectoryUnavailable).to_string())?;
    Ok(Some(koru_core::ProfileId::from_uuid(row.owner.as_uuid())))
}

enum Answer {
    /// The folder asked about is no longer on disk.
    Gone(DirectoryTarget),
    Snapshot(DirectoryRootsSnapshot),
    Resolved(
        PathBuf,
        DirectoryRootsSnapshot,
        ResolvedDirectory,
        Option<koru_core::ProfileId>,
    ),
    Attached(PathBuf, DirectoryRootsSnapshot),
    Listing(DirectoryTarget, DirectoryListing),
    Opened,
    IndexRefreshed(Result<(), String>),
    Unavailable,
}
#[derive(Clone)]
enum Selection {
    Create,
    Attach(WorkspaceId),
    Heading,
}

/// The tooltip key of the menu's *Show in Explorer* row.
pub(super) const REVEAL_TIP: u64 = 0x5245_5645;

/// `path` as a person writes it: without the `\\?\` prefix Windows' long-path
/// form puts in front, which the file manager does not take either.
fn shown_path(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{rest}"));
    }
    match text.strip_prefix(r"\\?\") {
        Some(rest) => PathBuf::from(rest),
        None => path.to_path_buf(),
    }
}

/// The *Show in …* row's label: the file manager this platform has.
pub(super) fn reveal_label() -> &'static str {
    label(if cfg!(target_os = "macos") {
        koru_i18n::Key::DirectoryShowInFinder
    } else {
        koru_i18n::Key::DirectoryShowInExplorer
    })
}
#[derive(Clone)]
struct OptionRow {
    name: String,
    selection: Selection,
}
impl MenuItem for OptionRow {
    fn label(&self) -> Cow<'_, str> {
        Cow::Borrowed(&self.name)
    }
    fn selectable(&self) -> bool {
        !matches!(self.selection, Selection::Heading)
    }
}
struct Choosing {
    title: String,
    intent: u64,
    path: PathBuf,
    menu: Menu<OptionRow>,
    enabled: Vec<bool>,
    a11y_ids: Vec<u64>,
    scroll: f32,
}
impl Choosing {
    fn band(&self, viewport: (f32, f32)) -> Rect {
        let panel = self.menu.panel(viewport);
        Rect::new(
            panel.x,
            panel.y,
            panel.w,
            panel.h.min((viewport.1 - panel.y - theme::NAV_PAD).max(0.)),
        )
    }
    fn keep_selected_visible(&mut self, viewport: (f32, f32)) {
        if let Some(index) = self.menu.hover {
            let row = self.menu.item_rect(viewport, index);
            let band = self.band(viewport);
            if row.y - self.scroll < band.y {
                self.scroll = (row.y - band.y).max(0.);
            }
            if row.y + row.h - self.scroll > band.y + band.h {
                self.scroll = (row.y + row.h - band.y - band.h).max(0.);
            }
        }
    }
}

#[derive(Default)]
pub(super) struct DirectoryUi {
    instance: Option<uuid::Uuid>,
    generations: Generations,
    workspace: Option<WorkspaceId>,
    pub(super) snapshot: Option<DirectoryRootsSnapshot>,
    jobs: Vec<Job>,
    expanded: Vec<DirectoryTarget>,
    listings: Vec<(DirectoryTarget, DirectoryListing)>,
    unavailable: Vec<DirectoryTarget>,
    chooser: Option<Choosing>,
    confirm: Option<(PathBuf, koru_ui::Choice)>,
    /// The confirmation asks whether to import a file Koru cannot show,
    /// rather than whether to add a folder.
    confirm_import: bool,
    confirm_geometry: Option<(Rect, Vec<Rect>)>,
    dormant: Option<DirectoryRootState>,
    release_dormant: Option<DirectoryRootId>,
    launch_path: Option<PathBuf>,
    /// **The workspace a launch attaches to without asking.** Set when the
    /// disk folder came from the Library's `+` › *External folder…*: that `+`
    /// sits in a workspace, so which workspace is already answered and the
    /// launch skips the chooser (the user's 2026-12-02 note: "don't show
    /// anything, just add it to the list").
    attach_here: Option<WorkspaceId>,
    reveal: Option<(u64, WorkspaceId, DirectoryTarget, bool)>,
    search_reveal: Option<DirectoryTarget>,
    /// A file opened from a search hit: its row is scrolled into view once
    /// listed, without taking the keyboard.
    file_reveal: Option<DirectoryTarget>,
    pub(super) supported: Option<bool>,
    pub(super) refresh_requested: std::cell::Cell<bool>,
    indexed_roots: std::collections::HashSet<DirectoryRootId>,
    pub(super) index_warning: Option<String>,
}
struct Job {
    ticket: Ticket,
    receiver: Receiver<Result<Answer, String>>,
}
#[derive(Debug, PartialEq, Eq)]
enum NavigationDelivery {
    Current,
    Replacement,
    Retired,
}
impl DirectoryUi {
    fn can_start_launch(&self) -> bool {
        !self.modal() && self.launch_path.is_none()
    }
    fn navigation_delivery(&self, origin: uuid::Uuid, intent: u64) -> NavigationDelivery {
        if self.instance != Some(origin) {
            NavigationDelivery::Replacement
        } else if self.generations.launch_is_current(intent) {
            NavigationDelivery::Current
        } else {
            NavigationDelivery::Retired
        }
    }
    fn work(
        &mut self,
        kind: RequestKind,
        f: impl FnOnce(koru_api_client::Client) -> Result<Answer, String> + Send + 'static,
    ) {
        // Unit tests inject directory replies without starting a Store transport.
        if cfg!(test) {
            return;
        }
        let ticket = self.generations.issue(kind);
        let root = crate::search::gateway_root();
        let (tx, rx) = mpsc::channel();
        let errors = tx.clone();
        if let Err(error) = std::thread::Builder::new()
            .name("koru-directory-ui".into())
            .spawn(move || {
                let scopes = &[
                    READ_SCOPE,
                    WRITE_SCOPE,
                    "store.read_documents",
                    "store.manage_workspaces",
                    koru_api_client::WORKSPACE_DESTROY_SCOPE,
                ];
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
                let _ = tx.send(client.map_err(|e| e.to_string()).and_then(|client| {
                    if !client.capabilities().iter().any(|capability| {
                        capability == koru_api_client::directory_roots::CAPABILITY
                    }) {
                        return Ok(Answer::Unavailable);
                    }
                    f(client)
                }));
            })
        {
            let _ = errors.send(Err(error.to_string()));
        }
        self.jobs.push(Job {
            ticket,
            receiver: rx,
        });
    }

    fn install_snapshot(&mut self, ticket: &Ticket, snapshot: DirectoryRootsSnapshot) -> bool {
        if !self.generations.accept_snapshot(ticket, snapshot.revision) {
            return false;
        }
        if let Some(previous) = &self.snapshot {
            for old in &previous.roots {
                // The same folder, still active. What Bots and agents may do
                // in it is a setting on the folder, not a different folder:
                // changing it keeps the tree open and its listings in hand.
                let preserved = snapshot.roots.iter().any(|new| {
                    new.status == DirectoryRootStatus::Active
                        && DirectoryRoot {
                            mcp_access: old.root.mcp_access,
                            ..new.root.clone()
                        } == old.root
                });
                if !preserved {
                    let id = old.root.id;
                    self.generations.invalidate_root(id);
                    self.listings.retain(|(target, _)| target.root != id);
                    self.unavailable.retain(|target| target.root != id);
                    self.expanded.retain(|target| target.root != id);
                }
            }
        }
        self.snapshot = Some(snapshot);
        self.supported = Some(true);
        self.indexed_roots.retain(|id| {
            self.snapshot.as_ref().is_some_and(|snapshot| {
                snapshot.roots.iter().any(|state| {
                    state.root.id == *id && state.status == DirectoryRootStatus::Active
                })
            })
        });
        if let Some(workspace) = self.workspace {
            let fresh: Vec<_> = self
                .snapshot
                .as_ref()
                .into_iter()
                .flat_map(|snapshot| &snapshot.roots)
                .filter(|state| {
                    state.root.workspace == store_id(workspace)
                        && state.status == DirectoryRootStatus::Active
                        && !self.indexed_roots.contains(&state.root.id)
                })
                .map(|state| state.root.id)
                .collect();
            if !fresh.is_empty() {
                self.indexed_roots.extend(fresh);
                if !cfg!(test) {
                    self.work(RequestKind::Index, move |client| {
                        if client.capabilities().iter().any(|capability| {
                            capability == koru_api_client::directory_roots::SEARCH_CAPABILITY
                        }) {
                            return Ok(Answer::IndexRefreshed(
                                client
                                    .directory_roots()
                                    .refresh(
                                        &koru_api_client::directory_roots::RefreshDirectories {
                                            workspace: store_id(workspace),
                                        },
                                    )
                                    .map(|_| ())
                                    .map_err(|error| error.to_string()),
                            ));
                        }
                        Ok(Answer::Opened)
                    });
                }
            }
        }
        true
    }

    fn cancel_launch(&mut self) {
        self.generations.cancel_launch();
        self.confirm = None;
        self.confirm_import = false;
        self.confirm_geometry = None;
        self.chooser = None;
        self.dormant = None;
        self.launch_path = None;
        self.attach_here = None;
        self.release_dormant = None;
        self.reveal = None;
    }
    pub(super) fn deadline(&self) -> Option<Instant> {
        (!self.jobs.is_empty()).then(|| Instant::now() + Duration::from_millis(30))
    }
    pub(super) fn modal(&self) -> bool {
        self.chooser.is_some() || self.confirm.is_some()
    }
}

impl MainView {
    pub(super) fn directory_modal_key(&mut self, key: &Key) -> bool {
        if self.file_close_open() {
            return self.file_close_key(key);
        }
        if let Some((_, choice)) = self.directory_ui.confirm.as_mut() {
            let answer = choice.key(key);
            self.directory_confirmation(answer);
        } else if let Some(choosing) = self.directory_ui.chooser.as_mut() {
            match key {
                Key::Named(NamedKey::Escape) => self.cancel_directory_launch(),
                Key::Named(NamedKey::ArrowUp) => choosing.menu.step(&choosing.enabled, -1),
                Key::Named(NamedKey::ArrowDown) => choosing.menu.step(&choosing.enabled, 1),
                Key::Named(NamedKey::Enter | NamedKey::Space) => {
                    if let Some(index) = choosing.menu.hover {
                        self.apply_directory_selection(index);
                    }
                }
                _ => {}
            }
            if let Some(choosing) = self.directory_ui.chooser.as_mut() {
                choosing.keep_selected_visible(self.viewport);
            }
        }
        true
    }
    fn directory_confirmation(&mut self, answer: koru_ui::ChoiceOutcome) {
        if let Some(binding) = self.directory_ui.dormant.clone() {
            match answer {
                koru_ui::ChoiceOutcome::Keep => {}
                koru_ui::ChoiceOutcome::Chosen(0) => {
                    self.directory_ui.dormant = None;
                    if let Some((path, _)) = self.directory_ui.confirm.take() {
                        let Some(intent) = self.directory_ui.generations.active_launch() else {
                            return;
                        };
                        self.directory_ui
                            .work(RequestKind::Mutation(intent), move |client| {
                                let catalog = client.catalog();
                                let workspace = binding.root.workspace.to_string();
                                let action = koru_api_client::WorkspaceLifecycleAction::Restore;
                                let consent = catalog
                                    .confirmation(&workspace, action)
                                    .map_err(|e| e.to_string())?;
                                catalog
                                    .lifecycle(&workspace, action, &consent.confirmation)
                                    .map_err(|e| e.to_string())?;
                                let api = client.directory_roots();
                                let snapshot = api.list().map_err(|e| e.to_string())?;
                                let resolved = api
                                    .resolve(&ResolveDirectory {
                                        path: DirectoryPath::from_path(&path),
                                    })
                                    .map_err(|e| e.to_string())?;
                                let owner = resolved_owner(&client, &resolved)?;
                                Ok(Answer::Resolved(path, snapshot, resolved, owner))
                            });
                    }
                }
                koru_ui::ChoiceOutcome::Chosen(1) => {
                    self.directory_ui.release_dormant = Some(binding.root.id);
                    self.directory_ui.dormant = None;
                    if let Some((_, _)) = self.directory_ui.confirm.take() {
                        if let Ok(path) = binding.root.path.to_path_buf() {
                            self.choose_directory_workspace(path);
                        }
                    }
                }
                _ => self.cancel_directory_launch(),
            }
            return;
        }
        match answer {
            koru_ui::ChoiceOutcome::Keep => {}
            koru_ui::ChoiceOutcome::Chosen(0) if self.directory_ui.confirm_import => {
                if let Some((path, _)) = self.directory_ui.confirm.take() {
                    self.ask_pane(PaneRequest::ImportFiles(
                        koru_workspace_host::ImportSourceSelection::Files(vec![path]),
                    ));
                }
                self.cancel_directory_launch();
            }
            koru_ui::ChoiceOutcome::Chosen(0) => {
                if let Some((path, _)) = self.directory_ui.confirm.take() {
                    self.choose_directory_workspace(path);
                }
            }
            _ => self.cancel_directory_launch(),
        }
    }
    pub(super) fn directory_modal_press(&mut self, x: f32, y: f32) -> bool {
        if self.file_close_open() {
            return self.file_close_press(x, y);
        }
        if let Some((_, choice)) = self.directory_ui.confirm.as_mut() {
            let answer = choice.mouse_down(&mut self.engine, self.viewport, x, y);
            self.directory_confirmation(answer);
        } else if let Some(choosing) = self.directory_ui.chooser.as_mut() {
            if let Some(index) = choosing
                .band(self.viewport)
                .contains(x, y)
                .then(|| choosing.menu.item_at(self.viewport, x, y + choosing.scroll))
                .flatten()
            {
                if choosing.enabled[index] {
                    self.apply_directory_selection(index);
                }
            } else {
                self.cancel_directory_launch();
            }
        }
        true
    }
    pub(super) fn directory_modal_move(&mut self, x: f32, y: f32) -> bool {
        if self.file_close_open() {
            return self.file_close_move(x, y);
        }
        if let Some((_, choice)) = self.directory_ui.confirm.as_mut() {
            choice.mouse_move(&mut self.engine, self.viewport, x, y)
        } else if let Some(choosing) = self.directory_ui.chooser.as_mut() {
            let hover = choosing
                .band(self.viewport)
                .contains(x, y)
                .then(|| choosing.menu.item_at(self.viewport, x, y + choosing.scroll))
                .flatten();
            let changed = choosing.menu.hover != hover;
            choosing.menu.hover = hover;
            changed
        } else {
            false
        }
    }
    pub(super) fn draw_directory_modal(&mut self, scene: &mut Scene, root: Affine) {
        if self.file_close_open() {
            self.draw_file_close(scene, root);
            return;
        }
        if let Some((_, choice)) = &self.directory_ui.confirm {
            self.directory_ui.confirm_geometry = Some((
                choice.panel(&mut self.engine, self.viewport),
                choice.answer_bounds(&mut self.engine, self.viewport),
            ));
            choice.draw(scene, root, &mut self.engine, self.viewport);
        }
        if let Some(choosing) = &self.directory_ui.chooser {
            draw_scene::fill(
                scene,
                root,
                theme::p().scrim,
                &draw_scene::rect(0., 0., self.viewport.0, self.viewport.1),
            );
            let band = choosing.band(self.viewport);
            scene.push_clip_layer(
                Fill::NonZero,
                root,
                &draw_scene::rect(band.x, band.y, band.w, band.h),
            );
            choosing.menu.draw(
                scene,
                root * Affine::translate((0., -f64::from(choosing.scroll))),
                &mut self.engine,
                self.viewport,
                &choosing.enabled,
            );
            scene.pop_layer();
        }
    }

    pub(super) fn directory_modal_scroll(&mut self, delta: MouseScrollDelta) {
        if self.file_close_open() {
            return;
        }
        if let Some(choosing) = self.directory_ui.chooser.as_mut() {
            let dy = match delta {
                MouseScrollDelta::LineDelta(_, y) => y * theme::ROW_H,
                MouseScrollDelta::PixelDelta(position) => position.y as f32,
            };
            let max = (choosing.menu.height() - choosing.band(self.viewport).h).max(0.);
            choosing.scroll = (choosing.scroll - dy).clamp(0., max);
        }
    }

    pub(super) fn begin_directory_launch(&mut self, path: PathBuf) -> bool {
        if !self.directory_ui.can_start_launch() {
            return false;
        }
        let intent = self.directory_ui.generations.begin_launch();
        self.directory_ui
            .instance
            .get_or_insert_with(uuid::Uuid::new_v4);
        self.directory_ui.launch_path = Some(path.clone());
        self.resolve_directory(path, intent);
        true
    }

    /// A disk folder chosen from the Library's `+`: the same launch, told to
    /// attach to the workspace in front instead of asking which.
    pub(super) fn begin_external_folder(&mut self, path: PathBuf) -> bool {
        if !self.begin_directory_launch(path) {
            return false;
        }
        self.directory_ui.attach_here = self.current_workspace();
        true
    }

    /// The workspace in front's attached folders that can be reached, as
    /// paths on disk: where *Add to folder* can put a file.
    pub(super) fn attached_folder_paths(&self) -> Vec<PathBuf> {
        let current = self.current_workspace();
        self.directory_ui
            .snapshot
            .as_ref()
            .map(|snapshot| {
                snapshot
                    .roots
                    .iter()
                    .filter(|state| {
                        state.status == DirectoryRootStatus::Active
                            && Some(app_id(state.root.workspace)) == current
                    })
                    .filter_map(|state| state.root.path.to_path_buf().ok())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The file at `target` on disk, while its attached folder is known.
    pub(super) fn directory_file_path(&self, target: &DirectoryTarget) -> Option<PathBuf> {
        let snapshot = self.directory_ui.snapshot.as_ref()?;
        let binding = snapshot
            .roots
            .iter()
            .find(|state| state.root.id == target.root)?;
        let root = binding.root.path.to_path_buf().ok()?;
        let relative = target.relative.to_path_buf().ok()?;
        Some(shown_path(&root.join(relative)))
    }

    /// The name of attached folder `root`, as its tree shows it.
    pub(super) fn directory_root_name(&self, root: DirectoryRootId) -> Option<String> {
        let snapshot = self.directory_ui.snapshot.as_ref()?;
        let binding = snapshot.roots.iter().find(|state| state.root.id == root)?;
        let path = binding.root.path.to_path_buf().ok()?;
        Some(
            path.file_name()
                .map_or_else(|| path.to_string_lossy(), |name| name.to_string_lossy())
                .into_owned(),
        )
    }

    /// Show `path` in the system's file manager, off the window thread.
    pub(super) fn reveal_on_disk(&mut self, path: PathBuf) {
        self.directory_ui.work(RequestKind::External, move |_| {
            koru_workspace_host::reveal::reveal(&path).map_err(|e| e.to_string())?;
            Ok(Answer::Opened)
        });
    }

    fn cancel_directory_launch(&mut self) {
        self.directory_ui.cancel_launch();
    }

    pub(super) fn directory_navigation_done(
        &mut self,
        origin: uuid::Uuid,
        intent: u64,
        path: PathBuf,
        result: Result<(), String>,
    ) -> bool {
        let delivery = self.directory_ui.navigation_delivery(origin, intent);
        if delivery == NavigationDelivery::Replacement {
            return match result {
                Ok(()) => self.begin_directory_launch(path),
                Err(error) => {
                    self.error = Some(ErrorDialog::new(ErrorReport::new(
                        label(koru_i18n::Key::DirectoryError),
                        error,
                    )));
                    true
                }
            };
        }
        if delivery == NavigationDelivery::Retired {
            return true;
        }
        match result {
            Ok(()) => self.resolve_directory(path, intent),
            Err(error) => {
                self.cancel_directory_launch();
                self.error = Some(ErrorDialog::new(ErrorReport::new(
                    label(koru_i18n::Key::DirectoryError),
                    error,
                )));
            }
        }
        true
    }

    pub(super) fn directory_navigation_cancel(&mut self, origin: uuid::Uuid, intent: u64) -> bool {
        if self.directory_ui.navigation_delivery(origin, intent) == NavigationDelivery::Current {
            self.cancel_directory_launch();
        }
        true
    }

    fn resolve_directory(&mut self, path: PathBuf, intent: u64) {
        if !self.directory_ui.generations.launch_is_current(intent) {
            return;
        }
        self.directory_ui
            .work(RequestKind::Launch(intent), move |client| {
                let api = client.directory_roots();
                let snapshot = api.list().map_err(|e| e.to_string())?;
                let resolved = api
                    .resolve(&ResolveDirectory {
                        path: DirectoryPath::from_path(&path),
                    })
                    .map_err(|e| e.to_string())?;
                let owner = resolved_owner(&client, &resolved)?;
                Ok(Answer::Resolved(path, snapshot, resolved, owner))
            });
    }

    pub(super) fn directory_action(&mut self, action: Action) -> bool {
        match action {
            Action::RootMenu(target, at) => {
                self.chrome_focus = None;
                self.ai_focused = false;
                self.open_directory_entry_menu(target, at);
                true
            }
            // The picker's own title says where the folder goes, so nothing
            // has to ask again once it is chosen.
            Action::Add => self.ask_pane(PaneRequest::ChooseDirectoryRoot {
                title: koru_i18n::fill(
                    label(koru_i18n::Key::LibraryAddExternalFolderTo),
                    &[&self.explore.heading_label()],
                ),
                start: None,
            }),
            Action::Toggle(target) => {
                if let Some(i) = self
                    .directory_ui
                    .expanded
                    .iter()
                    .position(|item| item == &target)
                {
                    self.directory_ui.expanded.remove(i);
                    self.refresh_directory_tree();
                } else {
                    self.directory_ui.expanded.push(target.clone());
                    self.directory_ui
                        .work(RequestKind::Listing(target.clone()), move |client| {
                            listing(&client, target)
                        });
                }
                true
            }
            Action::OpenFolder(target) => self.open_disk_folder(target),
            Action::Open(target) => self.open_directory_file(target),
            Action::OpenHere(target) => self.open_directory_file_here(target),
            Action::OpenInApp(target) => {
                self.directory_ui
                    .work(RequestKind::External, move |client| {
                        let path = client
                            .directory_roots()
                            .external_path(&target)
                            .map_err(|e| e.to_string())?
                            .to_path_buf()
                            .map_err(|e| e.to_string())?;
                        koru_window::open_path(&path).map_err(|e| e.to_string())?;
                        Ok(Answer::Opened)
                    });
                true
            }
        }
    }

    pub(super) fn directory_created(
        &mut self,
        intent: u64,
        result: Result<WorkspaceId, String>,
        path: PathBuf,
    ) -> bool {
        if !self.directory_ui.generations.launch_is_current(intent) {
            return false;
        }
        match result {
            Ok(workspace) => self.attach_directory(intent, workspace, path),
            Err(error) => {
                self.cancel_directory_launch();
                self.error = Some(ErrorDialog::new(ErrorReport::new(
                    label(koru_i18n::Key::DirectoryError),
                    error,
                )));
            }
        }
        true
    }

    pub(super) fn attach_directory(&mut self, intent: u64, workspace: WorkspaceId, path: PathBuf) {
        if !self.directory_ui.generations.launch_is_current(intent) {
            return;
        }
        let original = self
            .directory_ui
            .launch_path
            .clone()
            .unwrap_or_else(|| path.clone());
        let release_dormant = self.directory_ui.release_dormant;
        let revision = self
            .directory_ui
            .snapshot
            .as_ref()
            .map_or(0, |s| s.revision);
        self.directory_ui
            .work(RequestKind::Mutation(intent), move |client| {
                client
                    .directory_roots()
                    .attach(&AttachDirectory {
                        workspace: store_id(workspace),
                        path: DirectoryPath::from_path(&path),
                        expected_revision: revision,
                        release_dormant,
                    })
                    .map(|snapshot| Answer::Attached(original, snapshot))
                    .map_err(|e| e.to_string())
            });
    }

    fn choose_directory_workspace(&mut self, path: PathBuf) {
        let Some(intent) = self.directory_ui.generations.active_launch() else {
            return;
        };
        if let Some(workspace) = self.directory_ui.attach_here.take() {
            return self.attach_directory(intent, workspace, path);
        }
        let name = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy();
        let mut rows = vec![OptionRow {
            name: koru_i18n::fill(label(koru_i18n::Key::DirectoryNewWorkspace), &[&name]),
            selection: Selection::Create,
        }];
        let current = self.current_profile_id();
        if let Some(catalog) = self.workspace_controller.borrow().catalog_rows() {
            let mut entries: Vec<_> = catalog
                .iter()
                .filter(|row| row.verified_live() && !row.archived)
                .collect();
            entries.sort_by_key(|row| {
                (
                    Some(koru_core::ProfileId::from_uuid(row.owner.as_uuid())) != current,
                    row.owner,
                    row.position,
                )
            });
            let mut last = None;
            for row in entries {
                if last != Some(row.owner) {
                    let name = self
                        .pane_context
                        .as_ref()
                        .and_then(|(profiles, _, _, _)| {
                            profiles
                                .iter()
                                .find(|profile| profile.id.as_uuid() == row.owner.as_uuid())
                        })
                        .map(|profile| profile.name.clone())
                        .unwrap_or_else(|| row.owner.to_string());
                    rows.push(OptionRow {
                        name,
                        selection: Selection::Heading,
                    });
                    last = Some(row.owner);
                }
                rows.push(OptionRow {
                    name: row.name.clone(),
                    selection: Selection::Attach(app_id(row.id)),
                });
            }
        } else {
            rows.extend(
                self.workspaces()
                    .iter()
                    .filter(|row| row.deleted_at.is_none() && !row.archived)
                    .map(|row| OptionRow {
                        name: row.name.clone(),
                        selection: Selection::Attach(row.id),
                    }),
            );
        }
        let enabled = rows.iter().map(MenuItem::selectable).collect();
        let a11y_ids = rows
            .iter()
            .map(|_| self.directory_ui.generations.presentation_id())
            .collect();
        let mut menu = Menu::new(
            &mut self.engine,
            (self.viewport.0 * 0.3, self.viewport.1 * 0.2),
            rows,
        );
        menu.hover = Some(0);
        self.directory_ui.chooser = Some(Choosing {
            title: label(koru_i18n::Key::DirectoryChooseWorkspace).into(),
            intent,
            path,
            menu,
            enabled,
            a11y_ids,
            scroll: 0.,
        });
    }

    fn apply_directory_selection(&mut self, index: usize) {
        let Some(choosing) = self.directory_ui.chooser.take() else {
            return;
        };
        if !self
            .directory_ui
            .generations
            .launch_is_current(choosing.intent)
        {
            return;
        }
        let Some(row) = choosing.menu.items().get(index) else {
            return;
        };
        match row.selection.clone() {
            Selection::Create => {
                let name = choosing
                    .path
                    .file_name()
                    .unwrap_or(choosing.path.as_os_str())
                    .to_string_lossy()
                    .into_owned();
                self.ask_pane(PaneRequest::CreateWorkspaceForDirectory {
                    intent: choosing.intent,
                    name,
                    path: choosing.path,
                });
            }
            Selection::Attach(workspace) => {
                self.attach_directory(choosing.intent, workspace, choosing.path)
            }
            Selection::Heading => self.directory_ui.chooser = Some(choosing),
        }
    }

    pub(super) fn maintain_directories(&mut self) -> bool {
        let mutation_changed = self.maintain_directory_mutations();
        if self.directory_ui.refresh_requested.replace(false)
            && self.directory_ui.supported == Some(true)
        {
            // What is on disk may have moved — the window came back, an
            // entry was made or renamed: the cards in view are read again.
            self.disk_previews.refresh();
            if !self
                .directory_ui
                .jobs
                .iter()
                .any(|job| matches!(job.ticket.kind, RequestKind::Catalog))
            {
                self.directory_ui.work(RequestKind::Catalog, |client| {
                    client
                        .directory_roots()
                        .list()
                        .map(Answer::Snapshot)
                        .map_err(|error| error.to_string())
                });
            }
            // Coalesce reactivation with outstanding work. Only branches the
            // person expanded, and folders whose page is open, are
            // enumerated; never recursively scan a root.
            let targets = self.listed_targets();
            for target in targets {
                if self.directory_ui.jobs.iter().any(|job| matches!(&job.ticket.kind, RequestKind::Listing(pending) if pending == &target)) { continue; }
                self.directory_ui
                    .work(RequestKind::Listing(target.clone()), move |client| {
                        listing(&client, target)
                    });
            }
        }
        let current = self.current_workspace();
        if self.directory_ui.workspace != current {
            self.directory_ui.generations.workspace_changed();
            self.directory_ui.workspace = current;
            self.directory_ui.indexed_roots.clear();
            self.directory_ui.search_reveal = None;
            self.directory_ui.index_warning = None;
            self.directory_ui.listings.clear();
            self.directory_ui.unavailable.clear();
            self.directory_ui.expanded.clear();
            if self.directory_ui.supported != Some(false) {
                self.directory_ui.work(RequestKind::Catalog, |client| {
                    client
                        .directory_roots()
                        .list()
                        .map(Answer::Snapshot)
                        .map_err(|e| e.to_string())
                });
            }
            self.refresh_directory_tree();
        }
        self.ensure_disk_listings();
        let mut answers = Vec::new();
        self.directory_ui
            .jobs
            .retain(|job| match job.receiver.try_recv() {
                Ok(answer) => {
                    answers.push((job.ticket.clone(), answer));
                    false
                }
                Err(mpsc::TryRecvError::Empty) => true,
                Err(mpsc::TryRecvError::Disconnected) => {
                    answers.push((
                        job.ticket.clone(),
                        Err("Directory worker disconnected".into()),
                    ));
                    false
                }
            });
        let changed = mutation_changed || !answers.is_empty();
        for (ticket, answer) in answers {
            let live = self.directory_ui.generations.is_current(&ticket);
            if !live {
                // Newer catalog truth can arrive after cancellation, including
                // an already-authorized mutation. Never resume old navigation.
                match answer {
                    Ok(
                        Answer::Snapshot(snapshot)
                        | Answer::Attached(_, snapshot)
                        | Answer::Resolved(_, snapshot, _, _),
                    ) => {
                        self.directory_ui.install_snapshot(&ticket, snapshot);
                    }
                    _ => {}
                }
                continue;
            }
            match answer {
                Err(error) => {
                    if matches!(ticket.kind, RequestKind::Index) {
                        self.directory_ui.index_warning = Some(error);
                        if let Some(search) = &mut self.search {
                            search.set_directory_warning(self.directory_ui.index_warning.clone());
                        }
                        continue;
                    }
                    if let RequestKind::Listing(target) = &ticket.kind {
                        // A folder already known not to be readable is read
                        // again on every refresh; saying so once is enough.
                        if self.directory_ui.unavailable.contains(target) {
                            continue;
                        }
                        self.directory_ui.unavailable.push(target.clone());
                    }
                    if ticket.launch().is_some() {
                        self.cancel_directory_launch();
                    }
                    self.error = Some(ErrorDialog::new(ErrorReport::new(
                        label(koru_i18n::Key::DirectoryError),
                        error,
                    )))
                }
                Ok(Answer::Gone(target)) => self.disk_entry_gone(&target),
                Ok(Answer::Snapshot(snapshot)) => {
                    self.directory_ui.install_snapshot(&ticket, snapshot);
                }
                Ok(Answer::Attached(path, snapshot)) => {
                    self.directory_ui.install_snapshot(&ticket, snapshot);
                    self.directory_ui.release_dormant = None;
                    if let Some(intent) = ticket.launch() {
                        self.resolve_directory(path, intent);
                    }
                }
                Ok(Answer::Listing(target, listing)) => {
                    if !self.directory_ui.snapshot.as_ref().is_some_and(|snapshot| {
                        snapshot.roots.iter().any(|state| {
                            state.root.id == target.root
                                && state.status == DirectoryRootStatus::Active
                                && Some(app_id(state.root.workspace)) == current
                        })
                    }) {
                        continue;
                    }
                    self.directory_ui.listings.retain(|(key, _)| key != &target);
                    self.directory_ui.unavailable.retain(|key| key != &target);
                    self.directory_ui.listings.push((target, listing));
                }
                Ok(Answer::Resolved(path, snapshot, resolved, owner)) => {
                    let Some(intent) = ticket.launch() else {
                        continue;
                    };
                    if !self.directory_ui.install_snapshot(&ticket, snapshot) {
                        // Another operation committed after this read began.
                        // Resolve again against the current catalog before routing.
                        self.resolve_directory(path, intent);
                        continue;
                    }
                    if let Some(binding) = resolved.binding {
                        if binding.status == DirectoryRootStatus::Active {
                            let workspace = app_id(binding.root.workspace);
                            if self.current_workspace() != Some(workspace) {
                                if let Some(owner) = owner {
                                    self.ask_pane(PaneRequest::NavigateForDirectory {
                                        origin: self
                                            .directory_ui
                                            .instance
                                            .expect("launch has an originating view"),
                                        intent,
                                        path,
                                        profile: owner,
                                        workspace,
                                    });
                                }
                                continue;
                            }
                            self.directory_ui.reveal = Some((
                                intent,
                                workspace,
                                DirectoryTarget {
                                    root: binding.root.id,
                                    relative: resolved.relative,
                                },
                                resolved.is_directory,
                            ));
                        } else if binding.status == DirectoryRootStatus::Dormant {
                            let choice = koru_ui::Choice::new(
                                label(koru_i18n::Key::DirectoryRootsTitle),
                                label(koru_i18n::Key::DirectoryDormantBody),
                            )
                            .answer(label(koru_i18n::Key::WorkspacesRestoreDeleted))
                            .answer(label(koru_i18n::Key::DirectoryUseElsewhere))
                            .answer(label(koru_i18n::Key::WorkspacesCancel));
                            self.directory_ui.dormant = Some(binding);
                            self.directory_ui.confirm = Some((path, choice));
                        } else {
                            self.cancel_directory_launch();
                            self.error = Some(ErrorDialog::new(ErrorReport::new(
                                label(koru_i18n::Key::DirectoryError),
                                label(koru_i18n::Key::DirectoryUnavailable),
                            )));
                        }
                    } else {
                        if resolved.is_directory {
                            self.choose_directory_workspace(path);
                            continue;
                        }
                        // **A file no attached folder holds** (the user's note
                        // of 2026-12-03): a text file opens as a read-only
                        // preview whose banner offers what it can become;
                        // anything else asks whether to import it as a file.
                        // Neither attaches the folder it happens to sit in.
                        let name = path
                            .file_name()
                            .map(|name| name.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        if crate::panes::directory_tree::opens_as_text(&name) {
                            self.cancel_directory_launch();
                            self.open_file_preview(path);
                            continue;
                        }
                        let body =
                            koru_i18n::fill(label(koru_i18n::Key::FileImportPromptBody), &[&name]);
                        let choice = koru_ui::Choice::new(
                            label(koru_i18n::Key::FileImportPromptTitle),
                            body,
                        )
                        .answer(label(koru_i18n::Key::FilePreviewImportFile))
                        .answer(koru_i18n::t(
                            crate::format::lang(),
                            koru_i18n::Key::WorkspacesCancel,
                        ));
                        self.directory_ui.confirm_import = true;
                        self.directory_ui.confirm = Some((path, choice));
                    }
                }
                Ok(Answer::Opened) => {}
                Ok(Answer::IndexRefreshed(result)) => {
                    self.directory_ui.index_warning = result.err();
                    if let Some(search) = &mut self.search {
                        search.set_directory_warning(self.directory_ui.index_warning.clone());
                    }
                }
                Ok(Answer::Unavailable) => {
                    self.directory_ui.supported = Some(false);
                    self.directory_ui.snapshot = None;
                    if ticket.launch().is_some() {
                        self.error = Some(ErrorDialog::new(ErrorReport::new(
                            label(koru_i18n::Key::DirectoryError),
                            label(koru_i18n::Key::DirectoryUnavailable),
                        )));
                        self.cancel_directory_launch();
                    }
                }
            }
        }
        if changed {
            self.refresh_directory_tree();
        }
        if self
            .directory_ui
            .reveal
            .as_ref()
            .is_some_and(|(intent, workspace, _, _)| {
                self.directory_ui.generations.launch_is_current(*intent)
                    && Some(*workspace) == self.current_workspace()
            })
        {
            if let Some((_, _, item, is_directory)) = self.directory_ui.reveal.take() {
                if let Ok(relative) = item.relative.to_path_buf() {
                    let folder = if is_directory {
                        relative.as_path()
                    } else {
                        relative.parent().unwrap_or(Path::new(""))
                    };
                    let mut ancestors: Vec<_> = folder.ancestors().map(Path::to_path_buf).collect();
                    ancestors.reverse();
                    for ancestor in ancestors {
                        let branch = target(item.root, &ancestor);
                        if !self.directory_ui.expanded.contains(&branch) {
                            self.directory_action(Action::Toggle(branch));
                        }
                    }
                }
                // The row it lands on is the one the tree shows chosen — a
                // folder just added is selected where it now sits, a file is
                // opened in its folder.
                self.directory_ui.search_reveal = Some(item.clone());
                if !is_directory {
                    self.directory_action(Action::Open(item));
                }
                self.cancel_directory_launch();
                self.refresh_directory_tree();
            }
        }
        changed
    }

    pub(super) fn open_directory_search_target(
        &mut self,
        workspace: WorkspaceId,
        item: DirectoryTarget,
        kind: DirectoryEntryKind,
        match_text: Option<String>,
    ) -> bool {
        if self.search_only
            || self.current_workspace() != Some(workspace)
            || !self.directory_ui.snapshot.as_ref().is_some_and(|snapshot| {
                snapshot.roots.iter().any(|state| {
                    state.root.id == item.root
                        && state.root.workspace == store_id(workspace)
                        && state.status == DirectoryRootStatus::Active
                })
            })
        {
            return false;
        }
        self.retained_search = self.search.take();
        if kind == DirectoryEntryKind::Link {
            self.directory_action(Action::OpenInApp(item));
        } else {
            if let Ok(relative) = item.relative.to_path_buf() {
                let folder = if kind == DirectoryEntryKind::Directory {
                    relative.as_path()
                } else {
                    relative.parent().unwrap_or(Path::new(""))
                };
                let mut ancestors: Vec<_> = folder.ancestors().map(Path::to_path_buf).collect();
                ancestors.reverse();
                for ancestor in ancestors {
                    let branch = target(item.root, &ancestor);
                    if !self.directory_ui.expanded.contains(&branch) {
                        self.directory_action(Action::Toggle(branch));
                    }
                }
            }
            if kind == DirectoryEntryKind::File {
                self.directory_action(Action::Open(item.clone()));
                // **The row, on screen, and the words, in the file** — what a
                // document's hit does. The row is scrolled to and marked, not
                // given the keyboard: that stays with the file just opened.
                self.directory_ui.file_reveal = Some(item.clone());
                if let Some(text) = match_text
                    && let Some(file) = self.directory_file_tab_mut(&item)
                {
                    file.land_on_text(&text);
                }
                self.refresh_directory_tree();
            } else {
                if !self.sidebar.is_open() {
                    self.toggle_sidebar();
                }
                self.chrome_focus = None;
                self.ai_focused = false;
                self.explore.clear_focus();
                self.directory_ui.search_reveal = Some(item);
                self.refresh_directory_tree();
            }
        }
        true
    }

    /// **An external folder's menu, or an entry's inside one**: the window's
    /// own context menu, the one a Koru folder's row opens (the user,
    /// 2026-12-20: it "should look the same as the regular folder popover"),
    /// over the typed target. What it offers is decided now, from the
    /// catalog and the listing as they stand.
    pub(super) fn open_directory_entry_menu(&mut self, item: DirectoryTarget, at: (f32, f32)) {
        let root = item.root;
        if self.directory_modal_open() {
            return;
        }
        let Some(workspace) = self.current_workspace() else {
            return;
        };
        let Some(snapshot) = self.directory_ui.snapshot.as_ref() else {
            return;
        };
        let Some(binding) = snapshot
            .roots
            .iter()
            .find(|state| state.root.id == root && state.root.workspace == store_id(workspace))
        else {
            return;
        };
        let path = binding.root.path.to_path_buf().unwrap_or_default();
        let relative = item.relative.to_path_buf().unwrap_or_default();
        let is_root = relative.as_os_str().is_empty();
        // Its row in the tree, or — a card of a folder the tree has shut —
        // its folder's listing.
        let state = self.directory_entry_state(&item);
        let is_directory =
            is_root || state.is_some_and(|(kind, _)| kind == DirectoryEntryKind::Directory);
        let available = binding.status == DirectoryRootStatus::Active
            && (is_root || state.is_some_and(|(_, available)| available));
        // The path is the *Show in Explorer* row's tooltip, not a line of its
        // own; where nothing can show a folder, neither is offered.
        let items = super::context_menu::directory_entry_items(
            koru_workspace_host::reveal::is_supported(),
            is_root,
            is_directory,
            available,
            self.directory_mutations.supported,
            is_root.then(|| binding.root.mcp_access.allows_writing()),
        );
        let subject = super::context_menu::MenuSubject::DirectoryEntry {
            target: item,
            path: shown_path(&path.join(relative)),
            revision: snapshot.revision,
        };
        self.card_menu = false;
        let mut menu = super::context_menu::ContextMenu::new(&mut self.engine, subject, at, items);
        let enabled = self.enabled_items(&menu);
        menu.step(&enabled, 1);
        self.menu = Some(menu);
    }

    /// What a row of [`open_directory_entry_menu`](Self::open_directory_entry_menu)'s
    /// menu does, for the target the menu was opened over.
    pub(super) fn run_directory_entry_action(
        &mut self,
        target: DirectoryTarget,
        path: PathBuf,
        revision: u64,
        action: super::context_menu::MenuAction,
    ) -> bool {
        use super::context_menu::MenuAction;
        use super::directory_mutations::EntryAction;
        match action {
            MenuAction::DirectoryReveal => {
                self.tooltip.clear();
                self.reveal_on_disk(path);
            }
            MenuAction::DirectoryNewFile => {
                self.start_directory_entry_prompt(target, EntryAction::NewFile)
            }
            MenuAction::DirectoryNewFolder => {
                self.start_directory_entry_prompt(target, EntryAction::NewFolder)
            }
            MenuAction::DirectoryRename => {
                self.start_directory_entry_prompt(target, EntryAction::Rename)
            }
            MenuAction::DirectoryRecycle => {
                self.start_directory_entry_prompt(target, EntryAction::Recycle)
            }
            MenuAction::DirectoryRemove => {
                let Some(workspace) = self.current_workspace() else {
                    return false;
                };
                self.ask_pane(PaneRequest::RemoveDirectoryRoot {
                    workspace,
                    root: target.root,
                    expected_revision: revision,
                });
            }
            // The choice already in force asks for nothing.
            MenuAction::DirectoryMcpAccessIs { selected: true, .. } => {}
            MenuAction::DirectoryMcpAccessIs { write, .. } => {
                let Some(workspace) = self.current_workspace() else {
                    return false;
                };
                self.ask_pane(PaneRequest::SetDirectoryRootAccess {
                    workspace,
                    root: target.root,
                    access: if write {
                        DirectoryMcpAccess::ReadWrite
                    } else {
                        DirectoryMcpAccess::Read
                    },
                });
            }
            _ => return false,
        }
        true
    }

    /// **The attached folders as a change the host made left them**: a
    /// folder's access, set from its menu in this window or another. The
    /// tree is the same tree; the next menu shows the new choice, and the
    /// next change is asked against the revision the registry is at.
    pub(super) fn apply_directory_roots_snapshot(&mut self, snapshot: DirectoryRootsSnapshot) {
        let ticket = self.directory_ui.generations.issue(RequestKind::External);
        if self.directory_ui.install_snapshot(&ticket, snapshot) {
            self.refresh_directory_tree();
        }
    }

    pub(super) fn directory_context_key(
        &mut self,
        key: &Key,
        text: Option<&str>,
        mods: ModifiersState,
    ) -> bool {
        if !self.sidebar.is_open()
            || !self.explore.has_focus()
            || self.explore.focused_directory_row().is_none()
            || self.directory_modal_open()
        {
            return false;
        }
        if ![
            koru_keys::ShortcutId::DirectoryRootMenu,
            koru_keys::ShortcutId::DirectoryRootMenuKey,
        ]
        .iter()
        .any(|id| koru_keys::registry::get(*id).chord.matches(key, text, mods))
        {
            return false;
        }
        if let Some(action) = self.explore.focused_directory_menu(self.explore_area()) {
            self.directory_action(action);
        }
        true
    }

    pub(super) fn apply_removed_root_snapshot(
        &mut self,
        root: DirectoryRootId,
        snapshot: DirectoryRootsSnapshot,
    ) {
        let ticket = self.directory_ui.generations.issue(RequestKind::External);
        self.directory_ui.install_snapshot(&ticket, snapshot);
        self.directory_ui.generations.invalidate_root(root);
        if self
            .directory_ui
            .search_reveal
            .as_ref()
            .is_some_and(|target| target.root == root)
        {
            self.directory_ui.search_reveal = None;
        }
        self.refresh_directory_tree();
    }

    pub(super) fn directory_entry_changed(
        &mut self,
        source: &DirectoryTarget,
        destination: Option<&DirectoryTarget>,
        subtree: bool,
    ) {
        self.directory_ui.generations.invalidate_root(source.root);
        self.directory_ui
            .listings
            .retain(|(target, _)| target.root != source.root);
        if let Some(destination) = destination {
            for expanded in &mut self.directory_ui.expanded {
                if let Some(mapped) = koru_workspace_host::directory_roots::rename::remap(
                    expanded,
                    source,
                    destination,
                    subtree,
                ) {
                    *expanded = mapped;
                }
            }
            self.remap_disk_pages(source, destination, subtree);
        }
        self.directory_ui.refresh_requested.set(true);
        self.refresh_directory_tree();
    }

    pub(super) fn refresh_directory_tree(&mut self) {
        let mut rows = Vec::new();
        if let (Some(workspace), Some(snapshot)) =
            (self.current_workspace(), &self.directory_ui.snapshot)
        {
            let mut names = std::collections::HashMap::<String, usize>::new();
            for state in snapshot
                .roots
                .iter()
                .filter(|state| state.root.workspace == store_id(workspace))
            {
                if let Ok(path) = state.root.path.to_path_buf() {
                    let name = path
                        .file_name()
                        .unwrap_or(path.as_os_str())
                        .to_string_lossy()
                        .to_lowercase();
                    *names.entry(name).or_default() += 1;
                }
            }
            for state in snapshot
                .roots
                .iter()
                .filter(|state| state.root.workspace == store_id(workspace))
            {
                let root = &state.root;
                let path = root.path.to_path_buf().ok();
                let name = path
                    .as_ref()
                    .map(|p| {
                        p.file_name()
                            .unwrap_or(p.as_os_str())
                            .to_string_lossy()
                            .into_owned()
                    })
                    .unwrap_or_else(|| label(koru_i18n::Key::DirectoryUnavailable).into());
                let name = if names.get(&name.to_lowercase()).copied().unwrap_or(0) > 1 {
                    path.as_ref()
                        .map_or(name.clone(), |path| format!("{name} — {}", path.display()))
                } else {
                    name
                };
                self.directory_rows(
                    &mut rows,
                    target(root.id, Path::new("")),
                    name,
                    0,
                    DirectoryEntryKind::Directory,
                    state.status == DirectoryRootStatus::Active,
                );
            }
        }
        self.explore.directory_tree.enabled = self.current_workspace().is_some();
        self.explore.directory_tree.available = self.directory_ui.supported == Some(true);
        self.explore.set_directory_rows(rows);
        if let Some(target) = self.directory_ui.search_reveal.as_ref() {
            let area = self.explore_area();
            if self.explore.reveal_directory(area, target) {
                self.directory_ui.search_reveal = None;
            }
        }
        if let Some(target) = self.directory_ui.file_reveal.as_ref() {
            let area = self.explore_area();
            if self.explore.show_directory_row(area, target) {
                self.directory_ui.file_reveal = None;
            }
        }
        self.directory_rows_shown();
        // The pages over these folders show what the same listings say, and
        // Home lists the workspace's active attached folders at the root.
        self.refresh_disk_pages();
        self.refresh_library_pages();
        // ...and so does what `@` offers of them, and which mentions of them
        // can be reached from the workspace now in front.
        self.refresh_folder_mention_offer();
        if !self.directory_files.mentions.is_empty() {
            self.refresh_entity_folders();
        }
    }

    /// The names already in `folder`, as far as its listing is known: what a
    /// new entry's name must not take.
    pub(super) fn listed_names(&self, folder: &DirectoryTarget) -> Vec<String> {
        self.directory_ui
            .listings
            .iter()
            .filter(|(target, _)| target == folder)
            .flat_map(|(_, listing)| listing.entries.iter().map(|entry| entry.name.clone()))
            .collect()
    }
    fn directory_rows(
        &self,
        rows: &mut Vec<Row>,
        target: DirectoryTarget,
        name: String,
        depth: usize,
        kind: DirectoryEntryKind,
        available: bool,
    ) {
        let available = available && !self.directory_ui.unavailable.contains(&target);
        let expanded = self.directory_ui.expanded.contains(&target);
        rows.push(Row {
            target: target.clone(),
            name,
            depth,
            kind,
            expanded,
            available,
        });
        if expanded
            && let Some((_, listing)) = self
                .directory_ui
                .listings
                .iter()
                .find(|(key, _)| key == &target)
        {
            for entry in &listing.entries {
                self.directory_rows(
                    rows,
                    DirectoryTarget {
                        root: target.root,
                        relative: entry.relative.clone(),
                    },
                    entry.name.clone(),
                    depth + 1,
                    entry.kind,
                    available && entry.locally_available,
                );
            }
        }
    }
}

#[cfg(test)]
mod launch_tests;
#[cfg(test)]
mod tests;
