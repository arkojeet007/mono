// SPDX-License-Identifier: MPL-2.0

//! The composer's plus menu. Its recent rows come from the containing window;
//! selecting one writes the same document pill as the `@` picker.

use std::borrow::Cow;
use std::path::PathBuf;

use koru_ai_core::{AttachmentKind, ChatAttachmentId, ChatId, DocumentId, WorkspaceId};
use koru_i18n::{Key as TextKey, t};
use koru_ui::menu::{Anchor, MenuItem};
use koru_ui::popover::PopoverAlign;
use winit::keyboard::{Key, ModifiersState, NamedKey};

use crate::{
    ChatSurface, Choice, ChoiceOutcome, Focus, Menu, WorkingFolderRequest, attachments, icons,
    reader::Command,
};

/// Which native picker the containing window should show for Files and folders.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComputerPickerKind {
    File,
    Folder,
    WorkspaceFile,
}

/// One file import tied to the chat and attachment id selected before the
/// first network step, so failures can retry the same operation.
#[derive(Clone, Debug)]
pub struct WorkspaceImportRequest {
    pub op: uuid::Uuid,
    pub chat: ChatId,
    pub workspace: WorkspaceId,
    pub attachment: ChatAttachmentId,
    pub path: PathBuf,
}

#[derive(Clone)]
pub(super) enum PlusItem {
    NewThread(&'static str),
    Divider,
    Recent(&'static str),
    KoruContext(&'static str),
    UploadFiles(&'static str),
    AddFolder(&'static str),
    AddRoutine(&'static str),
    WorkInProject(&'static str, &'static str),
    Commands(&'static str),
    Skills(&'static str),
    SearchWeb(&'static str, bool),
    Back(&'static str),
    Document(DocumentId, String),
    Empty(&'static str),
}

impl MenuItem for PlusItem {
    fn label(&self) -> Cow<'_, str> {
        match self {
            Self::Divider => Cow::Borrowed(""),
            Self::NewThread(label)
            | Self::Recent(label)
            | Self::KoruContext(label)
            | Self::UploadFiles(label)
            | Self::AddFolder(label)
            | Self::AddRoutine(label)
            | Self::Commands(label)
            | Self::Skills(label)
            | Self::SearchWeb(label, _)
            | Self::Back(label)
            | Self::Empty(label) => Cow::Borrowed(label),
            Self::WorkInProject(label, _) => Cow::Borrowed(label),
            Self::Document(_, title) => Cow::Borrowed(title),
        }
    }

    fn icon(&self) -> Option<char> {
        match self {
            Self::NewThread(_) => Some(icons::PLUS),
            Self::Divider => None,
            Self::Recent(_) => Some(icons::CLOCK),
            Self::KoruContext(_) | Self::Document(_, _) => Some(icons::DOCUMENT),
            Self::UploadFiles(_) => Some(icons::PAPERCLIP),
            Self::AddFolder(_) => Some(icons::FOLDER),
            Self::AddRoutine(_) => Some(icons::CLOCK),
            Self::WorkInProject(..) => Some(icons::FOLDER),
            Self::Commands(_) | Self::Skills(_) => Some(icons::SPARKLE),
            Self::SearchWeb(_, on) => Some(if *on { icons::CHECK } else { icons::GLOBE }),
            Self::Back(_) => Some(icons::ARROW_LEFT),
            Self::Empty(_) => None,
        }
    }

    fn has_submenu(&self) -> bool {
        matches!(self, Self::Recent(_))
    }

    fn shortcut(&self) -> Option<String> {
        match self {
            Self::KoruContext(_) => Some("@".into()),
            Self::Commands(_) => Some("/".into()),
            Self::Skills(_) => Some("$".into()),
            Self::WorkInProject(_, hint) if !hint.is_empty() => Some((*hint).into()),
            _ => None,
        }
    }

    fn divider(&self) -> bool {
        matches!(self, Self::Divider)
    }
    fn selectable(&self) -> bool {
        !matches!(self, Self::Empty(_) | Self::Divider)
    }
}

impl ChatSurface {
    /// The containing window's resolved recents, newest first. A changed
    /// title updates the next open of the menu; a menu already under the
    /// pointer keeps the rows it was opened with.
    pub fn set_recent_documents(&mut self, documents: Vec<(DocumentId, String)>) -> bool {
        let picker_documents = documents
            .iter()
            .map(|(document, title)| {
                (
                    koru_core::DocumentId::from_uuid(document.as_uuid()),
                    title.clone(),
                )
            })
            .collect();
        let picker_changed = self.composer.set_recent_documents(picker_documents);
        if self.recent_documents == documents {
            return picker_changed;
        }
        self.recent_documents = documents;
        true
    }

    /// **The host's own choices for the composer's `@` picker**, listed
    /// above the pages: a Bot's conversation feeds the Bots that Bot may
    /// ask. This surface knows nothing about what they are. An empty
    /// section — the default — is the picker with pages only. `true` when
    /// what is drawn changed.
    pub fn set_mention_choices(&mut self, section: &crate::ExtraSection) -> bool {
        // A Room owns its recipient list. The host's broader list includes
        // non-members and can omit the Bot that owns the tab.
        if self.room_info().is_some() {
            return false;
        }
        self.composer.set_extras(section)
    }

    /// The choices the host last fed: empty for a surface nobody feeds.
    pub fn mention_choices(&self) -> &crate::ExtraSection {
        self.composer.extras()
    }

    /// Whether the composer's `@` picker is open: when a host that feeds
    /// it choices may want them fresh.
    pub fn mention_picker_open(&self) -> bool {
        self.composer.picker_open()
    }

    /// **The names the host knows mentioned Bots by now**, by id: what a
    /// sent message's mention reads as. One the host does not name reads as
    /// the name its link carried. `true` when a message's words changed.
    pub fn set_mention_names(
        &mut self,
        names: &std::collections::HashMap<uuid::Uuid, String>,
    ) -> bool {
        if self.mention_names == *names {
            return false;
        }
        self.mention_names = names.clone();
        // The shown text of every message mentioning one changes, so the
        // layout cache relays those cards and no others.
        self.messages_dirty = true;
        true
    }

    pub fn set_bot_faces(&mut self, mut faces: std::collections::HashMap<uuid::Uuid, u8>) -> bool {
        // The Room carries its own identities, even in a detached window or
        // when the sidebar roster has no individual Bot rows.
        if let Some(room) = self.room_info() {
            faces.extend(
                room.participants
                    .iter()
                    .filter_map(|p| Some((p.bot_id, p.avatar?))),
            );
        }
        if self.bot_faces == faces {
            return false;
        }
        self.bot_faces = faces;
        self.message_layouts.clear();
        self.composer.set_bot_faces(&self.bot_faces);
        if self.room_info().is_some() {
            self.update_room_mention_choices();
        }
        self.messages_dirty = true;
        true
    }

    /// Paint-only identity and pose for this Bot's live working label.
    pub fn set_working_bot(
        &mut self,
        face: u8,
        name: &str,
        pose: koru_draw::face::FacePose,
    ) -> bool {
        if let Some(bot) = &mut self.working_bot {
            let changed = bot.face != face || bot.name != name || bot.pose != pose;
            bot.face = face;
            if bot.name != name {
                bot.name = name.to_owned();
            }
            bot.pose = pose;
            changed
        } else {
            self.working_bot = Some(crate::work_view::WorkingBot {
                face,
                name: name.to_owned(),
                pose,
            });
            true
        }
    }

    fn plus_menu_at(&mut self, items: Vec<PlusItem>) {
        let button = self.plus_button();
        let wide = items
            .iter()
            .any(|item| matches!(item, PlusItem::WorkInProject(_, hint) if !hint.is_empty()));
        let mut menu = if wide {
            Menu::at_width(
                (button.x, button.y),
                items,
                Anchor::Cursor,
                (self.viewport.w - 16.0).min(430.0),
            )
        } else {
            Menu::new(&mut self.engine, (button.x, button.y), items)
        };
        let panel = self.toolbar_popover(
            button,
            menu.panel(self.menu_viewport()).w,
            menu.height(),
            PopoverAlign::Start,
        );
        menu.set_anchor((panel.x, panel.y));
        self.plus_menu = Some(menu);
    }

    pub fn take_add_routine_request(&mut self) -> bool {
        std::mem::take(&mut self.add_routine_requested)
    }

    /// Only a host that owns a writable bot conversation can start a sibling thread.
    pub fn offer_new_thread(&mut self, enabled: bool) {
        if enabled {
            self.thread_creation.get_or_insert(false);
        } else {
            self.thread_creation = None;
        }
    }

    pub fn take_new_thread_request(&mut self) -> bool {
        self.thread_creation.as_mut().is_some_and(std::mem::take)
    }

    pub(super) fn open_plus_menu(&mut self) {
        self.dismiss_popovers();
        let mut items = Vec::new();
        if self.thread_creation.is_some() {
            items.extend([
                PlusItem::NewThread(t(self.lang, TextKey::BotsNewConversation)),
                PlusItem::Divider,
            ]);
        }
        items.extend([
            PlusItem::Recent(t(self.lang, TextKey::HomeRecent)),
            PlusItem::KoruContext(t(self.lang, TextKey::AiComposerKoruContext)),
            PlusItem::UploadFiles(t(self.lang, TextKey::AiComposerUploadFiles)),
        ]);
        // A folder is attached by its path: absent where an owner does not
        // admit path references, as the working folder is where it keeps
        // the folder itself (`owned`).
        let offers = self.offers();
        if offers.path_references {
            items.push(PlusItem::AddFolder(t(
                self.lang,
                TextKey::AiComposerAddFolder,
            )));
        }
        if self.bot_chat_flow() && !self.bot_move_locked() {
            items.push(PlusItem::AddRoutine(t(self.lang, TextKey::BotsRoutineAdd)));
        }
        if self.transcript.as_ref().is_some_and(|transcript| {
            crate::agents::is_agent_provider(&transcript.chat.current_model.provider)
        }) {
            if offers.working_folder
                && self
                    .transcript
                    .as_ref()
                    .is_some_and(|transcript| transcript.messages.is_empty())
            {
                items.push(PlusItem::WorkInProject(
                    t(self.lang, TextKey::AiComposerWorkInProject),
                    if self.viewport.w >= 446.0 {
                        t(self.lang, TextKey::AiComposerWorkInProjectHint)
                    } else {
                        ""
                    },
                ));
            }
            items.push(PlusItem::Commands(t(
                self.lang,
                TextKey::AiComposerCommands,
            )));
            items.push(PlusItem::Skills(t(self.lang, TextKey::AiComposerSkills)));
        }
        if self.web_search_available() {
            items.push(PlusItem::SearchWeb(
                t(self.lang, TextKey::AiComposerSearchWeb),
                self.web_search_armed,
            ));
        }
        self.plus_menu_at(items);
    }

    fn open_recent_plus_menu(&mut self) {
        let mut items = vec![PlusItem::Back(t(self.lang, TextKey::Back))];
        if self.recent_documents.is_empty() {
            items.push(PlusItem::Empty(t(self.lang, TextKey::AiComposerNoRecent)));
        } else {
            items.extend(
                self.recent_documents
                    .iter()
                    .map(|(id, title)| PlusItem::Document(*id, title.clone())),
            );
        }
        self.plus_menu_at(items);
    }

    pub(super) fn choose_plus_item(&mut self, index: usize) -> bool {
        let Some(item) = self
            .plus_menu
            .as_ref()
            .and_then(|menu| menu.items().get(index))
            .cloned()
        else {
            return false;
        };
        match item {
            PlusItem::Divider => return false,
            PlusItem::NewThread(_) => {
                self.plus_menu = None;
                if let Some(request) = self.thread_creation.as_mut() {
                    *request = true;
                }
            }
            PlusItem::Recent(_) => self.open_recent_plus_menu(),
            PlusItem::AddRoutine(_) => {
                self.plus_menu = None;
                self.add_routine_requested = self.bot_chat_flow() && !self.bot_move_locked();
            }
            PlusItem::AddFolder(_) => {
                self.plus_menu = None;
                self.computer_picker_request = Some(ComputerPickerKind::Folder);
            }
            PlusItem::Back(_) => self.open_plus_menu(),
            PlusItem::UploadFiles(_) => {
                self.plus_menu = None;
                self.computer_picker_request = Some(ComputerPickerKind::File);
            }
            PlusItem::WorkInProject(..) => {
                self.plus_menu = None;
                if let Some(transcript) = &self.transcript {
                    self.working_folder_request = Some(WorkingFolderRequest {
                        chat: transcript.chat.id,
                        start: transcript
                            .chat
                            .agent_working_folder
                            .as_ref()
                            .map(PathBuf::from),
                    });
                }
            }
            PlusItem::SearchWeb(_, _) => {
                self.web_search_armed = !self.web_search_armed;
                self.open_plus_menu();
            }
            PlusItem::Commands(_) | PlusItem::Skills(_) => {
                let marker = if matches!(item, PlusItem::Commands(_)) {
                    "/"
                } else {
                    "$"
                };
                self.plus_menu = None;
                self.focus = Focus::Composer;
                self.composer.set_focused(true);
                self.composer.key(
                    &Key::Character(marker.into()),
                    Some(marker),
                    ModifiersState::empty(),
                );
                self.sync_skill_list();
            }
            PlusItem::KoruContext(_) => {
                self.plus_menu = None;
                self.focus = Focus::Composer;
                self.composer.set_focused(true);
                self.composer.key(
                    &Key::Character("@".into()),
                    Some("@"),
                    ModifiersState::empty(),
                );
            }
            PlusItem::Document(id, title) => {
                self.plus_menu = None;
                self.focus = Focus::Composer;
                self.composer.insert_document(id, &title);
            }
            PlusItem::Empty(_) => return false,
        }
        true
    }

    pub(super) fn plus_menu_mouse_down(&mut self, x: f32, y: f32) -> Option<bool> {
        if self.plus_button().contains(x, y) {
            if self.plus_menu.take().is_none() {
                self.open_plus_menu();
            }
            return Some(true);
        }
        let menu = self.plus_menu.as_ref()?;
        if let Some(index) = menu.item_at(self.menu_viewport(), x, y) {
            return Some(self.choose_plus_item(index));
        }
        self.plus_menu = None;
        Some(true)
    }

    pub(super) fn plus_menu_mouse_move(&mut self, x: f32, y: f32) -> Option<bool> {
        let viewport = self.menu_viewport();
        let menu = self.plus_menu.as_mut()?;
        let next = menu.item_at(viewport, x, y);
        let changed = menu.hover != next;
        menu.hover = next;
        Some(changed)
    }

    pub(super) fn plus_menu_key(&mut self, key: &Key) -> Option<bool> {
        let menu = self.plus_menu.as_mut()?;
        match key {
            Key::Named(NamedKey::Escape) => {
                self.plus_menu = None;
            }
            Key::Named(NamedKey::ArrowUp | NamedKey::ArrowDown) => {
                let enabled: Vec<_> = menu.items().iter().map(MenuItem::selectable).collect();
                menu.step(
                    &enabled,
                    if matches!(key, Key::Named(NamedKey::ArrowUp)) {
                        -1
                    } else {
                        1
                    },
                );
            }
            Key::Named(NamedKey::Enter | NamedKey::Space) => {
                let selected = menu.hover.unwrap_or(0);
                self.choose_plus_item(selected);
            }
            _ => return Some(false),
        }
        Some(true)
    }

    /// The host shows the native picker and answers through
    /// [`computer_path_chosen`](Self::computer_path_chosen).
    pub fn take_computer_picker_request(&mut self) -> Option<ComputerPickerKind> {
        self.computer_picker_request.take()
    }

    pub fn computer_path_chosen(&mut self, kind: ComputerPickerKind, path: PathBuf) -> bool {
        if !path.is_absolute() {
            return false;
        }
        match kind {
            ComputerPickerKind::Folder => self.attach_reference_path(path, AttachmentKind::Folder),
            ComputerPickerKind::WorkspaceFile => self.begin_workspace_import(path),
            // With no path reference to choose, there is no choice: the file
            // is stored, the one way an owned conversation takes it (`owned`).
            ComputerPickerKind::File if !self.offers().path_references => {
                self.begin_workspace_import(path)
            }
            ComputerPickerKind::File => {
                let dialog = Choice::new(
                    t(self.lang, TextKey::AiComputerFileChoiceTitle),
                    t(self.lang, TextKey::AiComputerFileChoiceBody),
                )
                .answer(t(self.lang, TextKey::AiComputerAddToWorkspace))
                .answer(t(self.lang, TextKey::AiComputerAttachReference))
                .defaulting_to(0);
                self.computer_file_choice = Some((path, dialog));
                true
            }
        }
    }

    pub fn take_workspace_import_request(&mut self) -> Option<WorkspaceImportRequest> {
        self.workspace_import_request.take()
    }

    /// The Files host answered the exact import operation it was given.
    /// A successful import starts the owned chat copy; a failure keeps the
    /// provisional chip and operation id for retry.
    pub fn workspace_file_imported(
        &mut self,
        op: uuid::Uuid,
        result: Result<DocumentId, String>,
    ) -> bool {
        let Some(request) = self
            .workspace_imports
            .values()
            .find(|request| request.op == op)
            .cloned()
        else {
            return false;
        };
        match result {
            Ok(document) => {
                self.workspace_import_documents
                    .insert(request.attachment, document);
                self.copy_imported_workspace_file(&request, document);
            }
            Err(message) => {
                tracing::debug!(target: "koru_ai::ui", op = %op, reason = %message, "Files import for chat failed");
                self.fail_workspace_import(&request, TextKey::AiComputerImportFailed);
            }
        }
        true
    }

    pub(super) fn copy_imported_workspace_file(
        &mut self,
        request: &WorkspaceImportRequest,
        document: DocumentId,
    ) {
        if !self.queue_command(Command::CopyWorkspaceFile(
            request.chat,
            koru_ai_wire::FromWorkspaceAttachmentRequest {
                id: request.attachment,
                workspace: request.workspace,
                document,
            },
        )) {
            self.fail_workspace_import(request, TextKey::AiComputerCopyFailed);
        }
    }

    pub(super) fn fail_workspace_import(&mut self, request: &WorkspaceImportRequest, key: TextKey) {
        if let Some(draft) = self.strips.draft_mut(request.chat, request.attachment) {
            draft.state = attachments::DraftState::Failed { retryable: true };
        }
        if self.shown_chat_id() == Some(request.chat) {
            self.status = Some(t(self.lang, key).to_owned());
        }
    }

    pub(super) fn retry_workspace_import(&mut self, chat: ChatId, id: ChatAttachmentId) -> bool {
        let Some(request) = self.workspace_imports.get(&id).cloned() else {
            return false;
        };
        if request.chat != chat {
            return false;
        }
        if let Some(draft) = self.strips.draft_mut(chat, id) {
            draft.state = attachments::DraftState::Storing;
        }
        // No grant where an owner keeps the access: what the grant's answer
        // would have done, done now (`owned`).
        if !self.offers().tool_access {
            match self
                .workspace_import_documents
                .get(&request.attachment)
                .copied()
            {
                Some(document) => self.copy_imported_workspace_file(&request, document),
                None => self.workspace_import_request = Some(request),
            }
            return true;
        }
        if self.queue_command(Command::AddGrants(
            chat,
            Some(request.workspace),
            Vec::new(),
            request.op,
        )) {
            self.pending_workspace_import_grant = Some((request.op, request));
        } else {
            self.fail_workspace_import(&request, TextKey::AiComputerGrantFailed);
        }
        true
    }

    fn attach_reference_path(&mut self, path: PathBuf, kind: AttachmentKind) -> bool {
        if !self.offers().path_references {
            return false;
        }
        let Some(chat) = self.shown_chat_id() else {
            return false;
        };
        if self.chat_unmade() {
            if !self.make_unmade_chat() {
                return false;
            }
            self.pending_computer_reference = Some((chat, path, kind));
        } else {
            self.add_draft(chat, attachments::Draft::reference(path, kind));
        }
        true
    }

    pub(super) fn finish_computer_file_choice(&mut self, outcome: ChoiceOutcome) -> bool {
        let Some((path, _)) = self.computer_file_choice.take() else {
            return false;
        };
        match outcome {
            ChoiceOutcome::Keep => {
                // The caller has already updated the dialog's focus/hover.
                // Keep its state by returning before taking it.
                unreachable!("Keep is handled by the input wrappers")
            }
            ChoiceOutcome::Dismiss => true,
            ChoiceOutcome::Chosen(0) => self.begin_workspace_import(path),
            ChoiceOutcome::Chosen(1) => self.attach_reference_path(path, AttachmentKind::File),
            ChoiceOutcome::Chosen(_) => true,
        }
    }

    fn begin_workspace_import(&mut self, path: PathBuf) -> bool {
        let (Some(chat), Some(workspace)) = (self.shown_chat_id(), self.context_workspace) else {
            self.status = Some(t(self.lang, TextKey::AiComputerChooseWorkspace).to_owned());
            return true;
        };
        if !self.make_unmade_chat() {
            return true;
        }
        let op = uuid::Uuid::new_v4();
        let request = WorkspaceImportRequest {
            op,
            chat,
            workspace,
            attachment: ChatAttachmentId::new(),
            path,
        };
        self.add_draft(
            chat,
            attachments::Draft::workspace_pending(request.attachment, &request.path),
        );
        if !self
            .strips
            .get(chat)
            .iter()
            .any(|draft| draft.id == request.attachment)
        {
            return true;
        }
        self.workspace_imports
            .insert(request.attachment, request.clone());
        // An owner keeps the conversation's access: no grant is asked, and
        // the import goes straight to the Files host (`owned`).
        if !self.offers().tool_access {
            self.workspace_import_request = Some(request);
            return true;
        }
        if self.queue_command(Command::AddGrants(chat, Some(workspace), Vec::new(), op)) {
            self.pending_workspace_import_grant = Some((op, request));
        } else {
            self.status = Some(t(self.lang, TextKey::AiComputerGrantFailed).to_owned());
            if let Some(draft) = self.strips.draft_mut(chat, request.attachment) {
                draft.state = attachments::DraftState::Failed { retryable: true };
            }
        }
        true
    }

    pub(super) fn computer_choice_key(&mut self, key: &Key) -> Option<bool> {
        let (_, choice) = self.computer_file_choice.as_mut()?;
        let outcome = choice.key(key);
        Some(match outcome {
            ChoiceOutcome::Keep => true,
            choice => self.finish_computer_file_choice(choice),
        })
    }

    pub(super) fn computer_choice_mouse_down(&mut self, x: f32, y: f32) -> Option<bool> {
        let (_, choice) = self.computer_file_choice.as_mut()?;
        let outcome = choice.mouse_down(
            &mut self.engine,
            (self.viewport.w, self.viewport.h),
            x - self.viewport.x,
            y - self.viewport.y,
        );
        Some(match outcome {
            ChoiceOutcome::Keep => true,
            choice => self.finish_computer_file_choice(choice),
        })
    }
}

#[cfg(test)]
mod tests;
