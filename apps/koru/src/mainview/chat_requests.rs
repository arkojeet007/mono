// SPDX-License-Identifier: MPL-2.0

//! Work a conversation asks of its window. A host can answer a request
//! here or pass the owned value to the main window. Pull just before acting:
//! opening a tab may change the source of the very next request.
//!
//! The calling window keeps its pickers, secrets and tab-bound dialogs.
//! Their answers have to reach the very surface that asked. Keyboard and
//! dictation follow focus independently of these one-shot requests.

use super::{AiChatFolderSource, MainView, file_preview, tab::TabView};
use crate::bots::{BotView, routine_note::NoteSource, view::OpenRequest};
use koru_ai_core::bots::{BotId, MetricsScope};
use koru_ai_provider::{CredentialStore, OsCredentialStore, SecretString};
use koru_ai_ui::ChatSurface;
use koru_delegate_core::ScheduleId;
use koru_editor::{OpenWhere, trigger::DocumentTarget};
use koru_workspace_host::PaneRequest;

#[cfg(test)]
mod tests;

pub(super) fn computer_picker(kind: koru_ai_ui::ComputerPickerKind) -> PaneRequest {
    let key = match kind {
        koru_ai_ui::ComputerPickerKind::File | koru_ai_ui::ComputerPickerKind::WorkspaceFile => {
            koru_i18n::Key::AiComputerFileChoiceTitle
        }
        koru_ai_ui::ComputerPickerKind::Folder => koru_i18n::Key::AiComposerComputerFolder,
    };
    PaneRequest::ChooseAiComputer {
        title: koru_i18n::t(crate::format::lang(), key).to_owned(),
        folder: kind == koru_ai_ui::ComputerPickerKind::Folder,
    }
}

pub(crate) enum ChatRequest {
    Link {
        link: koru_link::KoruLink,
        choose_place: bool,
    },
    Page(DocumentTarget),
    Terminal(koru_ai_ui::OpenTerminal),
    Forward(String),
    Attachment(koru_ai_ui::AttachmentOpenRequest),
    AgentSettings,
    SignInAgent(String),
    SignInAgentTerminal(String),
    OpenAgentSignIn(String),
    CancelAgentSignIn(String),
    UpdateAgent(String),
    Bot(OpenRequest),
    Metrics(ScheduleId),
    EditRoutine(BotId, ScheduleId),
    Note {
        bot: BotId,
        source: NoteSource,
        name: String,
    },
    RestoreMemory {
        workspace: koru_core::WorkspaceId,
        document: koru_core::DocumentId,
    },
}

impl ChatRequest {
    fn take_card_action(chat: &mut ChatSurface) -> Option<Self> {
        if let Some(id) = chat.take_routine_metrics_request() {
            return Some(Self::Metrics(ScheduleId::from_uuid(id)));
        }
        let (bot, routine, _) = chat.take_routine_edit_request()?;
        Some(Self::EditRoutine(
            BotId::from_uuid(bot),
            ScheduleId::from_uuid(routine),
        ))
    }

    pub(super) fn take_restore_memory(view: &mut BotView) -> Option<Self> {
        let (workspace, document) = view.take_restore_memory_request()?;
        Some(Self::RestoreMemory {
            workspace,
            document,
        })
    }
}

/// A chat can be hosted alone. The main window also has a right-hand
/// pane and background conversations with outstanding requests.
pub(crate) trait ChatHost {
    fn handle_chat_request(&mut self, request: ChatRequest) -> bool;
    fn active_chat(&mut self) -> Option<&mut ChatSurface>;
    fn active_bot(&mut self) -> Option<&mut BotView>;

    fn chat_pane(&mut self) -> Option<&mut ChatSurface> {
        None
    }

    fn first_chat_tab<T>(&mut self, take: fn(&mut ChatSurface) -> Option<T>) -> Option<T> {
        self.active_chat().and_then(take)
    }

    fn pane_or_active<T>(&mut self, take: fn(&mut ChatSurface) -> Option<T>) -> Option<T> {
        self.chat_pane()
            .and_then(take)
            .or_else(|| self.active_chat().and_then(take))
    }

    fn open_pending_ai_document(&mut self) -> bool {
        // Place requests from either source precede ordinary links.
        if let Some(link) = self.pane_or_active(ChatSurface::take_place_document_request) {
            return self.handle_chat_request(ChatRequest::Link {
                link,
                choose_place: true,
            });
        }
        self.pane_or_active(ChatSurface::take_open_document_request)
            .is_some_and(|link| {
                self.handle_chat_request(ChatRequest::Link {
                    link,
                    choose_place: false,
                })
            })
    }

    fn open_pending_terminal(&mut self) -> bool {
        self.chat_pane()
            .and_then(ChatSurface::take_open_terminal_request)
            .or_else(|| self.first_chat_tab(ChatSurface::take_open_terminal_request))
            .is_some_and(|ask| self.handle_chat_request(ChatRequest::Terminal(ask)))
    }

    fn open_pending_forward(&mut self) -> bool {
        self.chat_pane()
            .and_then(ChatSurface::take_forward_request)
            .or_else(|| self.first_chat_tab(ChatSurface::take_forward_request))
            .is_some_and(|markdown| self.handle_chat_request(ChatRequest::Forward(markdown)))
    }

    fn open_pending_routine_edit(&mut self) -> bool {
        self.active_chat()
            .and_then(ChatRequest::take_card_action)
            .is_some_and(|ask| self.handle_chat_request(ask))
    }

    fn open_pending_bot_role(&mut self) -> bool {
        self.active_bot()
            .and_then(BotView::take_document_request)
            .is_some_and(|target| self.handle_chat_request(ChatRequest::Page(target)))
    }

    fn open_pending_bot_providers(&mut self) -> bool {
        self.active_bot()
            .is_some_and(BotView::take_manage_providers)
            && self.handle_chat_request(ChatRequest::AgentSettings)
    }

    fn open_pending_ai_attachment(&mut self) -> bool {
        self.pane_or_active(ChatSurface::take_attachment_open_request)
            .is_some_and(|file| self.handle_chat_request(ChatRequest::Attachment(file)))
    }

    fn open_chat_settings(&mut self) -> bool {
        // Drain both even when the pane asked. Show one Settings tab.
        let pane = self
            .chat_pane()
            .is_some_and(ChatSurface::take_agent_settings_request);
        let tab = self
            .active_chat()
            .is_some_and(ChatSurface::take_agent_settings_request);
        (pane || tab) && self.handle_chat_request(ChatRequest::AgentSettings)
    }

    fn open_chat_target(&mut self) -> bool {
        self.active_bot()
            .and_then(BotView::take_open_request)
            .is_some_and(|request| self.handle_chat_request(ChatRequest::Bot(request)))
    }

    fn open_routine_notes(&mut self) {
        if let Some(view) = self.active_bot()
            && let Some((name, bot)) = view.take_seen_list_request().zip(view.context_bot())
        {
            self.handle_chat_request(ChatRequest::Note {
                bot,
                source: NoteSource::Seen(name.clone()),
                name,
            });
        }
    }
}

impl ChatHost for MainView {
    fn chat_pane(&mut self) -> Option<&mut ChatSurface> {
        Some(&mut self.ai_chat)
    }

    fn active_chat(&mut self) -> Option<&mut ChatSurface> {
        if self.page_live() {
            return self.page_surface_mut();
        }
        self.active_view()
            .chat_view_mut()
            .map(|view| view.dictation_surface_mut())
    }

    fn active_bot(&mut self) -> Option<&mut BotView> {
        match self.active_view() {
            TabView::Bot(view) => Some(view),
            _ => None,
        }
    }

    fn first_chat_tab<T>(&mut self, take: fn(&mut ChatSurface) -> Option<T>) -> Option<T> {
        if let Some(request) = self.page_surface_mut().and_then(take) {
            return Some(request);
        }
        self.panes
            .iter_groups_mut()
            .flat_map(|(_, group)| group.iter_tabs_mut())
            .filter_map(|tab| tab.view.chat_view_mut())
            .find_map(|view| take(view.dictation_surface_mut()))
    }

    fn handle_chat_request(&mut self, request: ChatRequest) -> bool {
        match request {
            ChatRequest::Link { link, choose_place } => {
                self.open_ai_document_link(link, choose_place)
            }
            ChatRequest::Page(target) => self.open_document_target(target, OpenWhere::NewTab),
            ChatRequest::Terminal(ask) => self.open_terminal_in(&ask.directory, &ask.program),
            ChatRequest::Forward(markdown) => self.open_forward_menu(markdown),
            ChatRequest::Attachment(file) => {
                if let Some(path) = file.reference_path.as_ref() {
                    if path.is_dir() {
                        self.ask_pane(PaneRequest::RevealPath(path.clone()));
                        return true;
                    }
                    if self.open_code_file_tab(path.clone()) {
                        return true;
                    }
                }
                self.file_preview = Some(file_preview::FilePreview::open(file));
                true
            }
            ChatRequest::AgentSettings => {
                self.open_settings_page(koru_settings_ui::PageId::AgentProviders)
            }
            ChatRequest::SignInAgent(key) => self.sign_in_agent(&key),
            ChatRequest::SignInAgentTerminal(key) => self.sign_in_agent_in_terminal(&key),
            ChatRequest::OpenAgentSignIn(key) => self.open_agent_sign_in_page(&key),
            ChatRequest::CancelAgentSignIn(key) => self.cancel_agent_sign_in(&key),
            ChatRequest::UpdateAgent(key) => self.update_agent(&key),
            ChatRequest::Bot(request) => self.open_bot_request(request),
            ChatRequest::Metrics(schedule) => self.open_metrics(MetricsScope::Routine(schedule)),
            ChatRequest::EditRoutine(bot, schedule) => self.request_routine_editor(bot, schedule),
            ChatRequest::Note { bot, source, name } => self.open_routine_note(bot, source, &name),
            ChatRequest::RestoreMemory {
                workspace,
                document,
            } => {
                self.ask_pane(PaneRequest::RestoreDocumentIn {
                    workspace,
                    document,
                });
                true
            }
        }
    }
}

impl MainView {
    pub(super) fn open_agent_settings_from_chat(&mut self) -> bool {
        self.open_chat_settings()
    }

    pub(super) fn drain_bot_child_open(&mut self) -> bool {
        self.open_chat_target()
    }

    pub(super) fn save_pictures_from_chat(&mut self) {
        let pane = self.ai_chat.take_picture_save();
        let tab = self.active_chat().and_then(ChatSurface::take_picture_save);
        for (name, bytes) in pane.into_iter().chain(tab) {
            self.ask_pane(PaneRequest::SavePicture {
                name,
                bytes: std::sync::Arc::from(&bytes[..]),
            });
        }
    }

    pub(super) fn reveal_paths_from_chat(&mut self) {
        let pane = self.ai_chat.take_reveal_path_request();
        let tab = self
            .active_chat()
            .and_then(ChatSurface::take_reveal_path_request);
        for path in pane.into_iter().chain(tab) {
            self.ask_pane(PaneRequest::RevealPath(path));
        }
    }

    /// A picker answers its own chat. Only ordinary AI tabs can pick a
    /// working folder here. A Bot has a separate owner and draft identity.
    fn take_chat_picker<T>(
        &mut self,
        take: fn(&mut ChatSurface) -> Option<T>,
    ) -> Option<(AiChatFolderSource, T)> {
        if let Some(request) = take(&mut self.ai_chat) {
            return Some((AiChatFolderSource::Pane, request));
        }
        let request = take(self.active_chat()?)?;
        Some((AiChatFolderSource::AiChatTab, request))
    }

    pub(super) fn ask_pending_ai_chat_folder(&mut self) {
        let (source, request) = if let Some(request) = self.ai_chat.take_working_folder_request() {
            (AiChatFolderSource::Pane, request)
        } else if let TabView::AiChat(view) = self.active_view()
            && let Some(request) = view.take_working_folder_request()
        {
            (AiChatFolderSource::AiChatTab, request)
        } else {
            self.ask_pending_bot_folder();
            return;
        };
        self.ai_chat_folder_ask = Some((source, request.chat));
        self.bot_create_folder_ask = None;
        self.ask_pane(PaneRequest::ChooseAiChatFolder {
            title: koru_i18n::t(crate::format::lang(), koru_i18n::Key::AiAgentChooseFolder)
                .to_owned(),
            start: request.start,
        });
    }

    pub(super) fn ask_pending_ai_computer(&mut self) {
        let Some((source, kind)) = self.take_chat_picker(ChatSurface::take_computer_picker_request)
        else {
            return;
        };
        self.ai_computer_ask = Some((source, kind));
        self.ask_pane(computer_picker(kind));
    }

    pub(super) fn ask_pending_ai_import(&mut self) {
        let Some((source, request)) =
            self.take_chat_picker(ChatSurface::take_workspace_import_request)
        else {
            return;
        };
        self.ai_import_asks
            .insert(request.op, (source, request.chat));
        self.ask_pane(PaneRequest::ImportAiWorkspaceFile {
            op: request.op,
            workspace: koru_core::WorkspaceId::from_uuid(request.workspace.as_uuid()),
            path: request.path,
        });
    }

    /// Consume the one secret-bearing handoff immediately into the provider's
    /// zeroizing vault type. No gateway request, log, or persisted UI setting
    /// ever carries the key.
    pub(super) fn save_pending_ai_credential(&mut self) -> bool {
        enum Source {
            Pane,
            AiChatTab,
        }
        let (request, source) = if let Some(request) = self.ai_chat.take_openai_credential_request()
        {
            (Some(request), Source::Pane)
        } else if let TabView::AiChat(view) = self.active_view() {
            (view.take_openai_credential_request(), Source::AiChatTab)
        } else {
            (None, Source::Pane)
        };
        let Some(request) = request else {
            return false;
        };
        let account = format!("koru-{}", koru_channel::segment());
        let result = match request.into_secret() {
            Some(secret) => SecretString::new(secret)
                .and_then(|secret| OsCredentialStore.save_openai(&account, secret)),
            None => OsCredentialStore.remove_openai(&account),
        }
        .map_err(|error| error.public_message);
        match source {
            Source::Pane => self.ai_chat.openai_credential_saved(result),
            Source::AiChatTab => {
                if let TabView::AiChat(view) = self.active_view() {
                    view.openai_credential_saved(result)
                } else {
                    false
                }
            }
        }
    }
}
