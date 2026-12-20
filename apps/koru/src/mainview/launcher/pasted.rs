// SPDX-License-Identifier: MPL-2.0

//! **What was pasted into the Launcher, made into what was chosen.** The
//! Launcher it was pasted into says that it is being saved and keeps it until
//! the Store has it, so a save that fails or is stopped loses nothing.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use koru_core::NodeId;
use koru_i18n::fill;
use koru_search_ui::{Pasted, PastedUse, Progress};
use koru_store_core::ids::DocumentId as StoreDocument;
use koru_workspace::pasted::{Content, Failure, ImportWarning, Into, Saved, Saving};
use koru_workspace_host::{ImportNoticeTarget, NavigationTarget};

use super::*;
use crate::mainview::ToastPayload;
use crate::mainview::reader_offer::import_notice_action;
use crate::search::{SearchSurface, host_disposition};

type Ended = Result<Saved, Failure>;

/// A save on its way.
pub(super) struct Keeping {
    pasted: Arc<Pasted>,
    into: Into,
    /// What it is called where it is said to be saved.
    name: String,
    /// The workspace it goes to, by name.
    place: String,
    /// The page and the name of the list a task goes to.
    list: (RailTarget, String),
    disposition: Disposition,
    ended: Receiver<Ended>,
    /// Dropping it lets the save go on to its end.
    saving: Option<Saving>,
}

fn word(key: Word) -> &'static str {
    t(crate::format::lang(), key)
}

impl MainView {
    /// Save it as files, a document or a task. The Launcher waits.
    pub(super) fn keep_pasted(
        &mut self,
        pasted: Arc<Pasted>,
        into: PastedUse,
        note: String,
        disposition: Disposition,
    ) -> bool {
        let Some((workspace, client)) = self.current_workspace().zip(self.delegate_client.clone())
        else {
            self.refuse_pasted(&pasted, word(Word::LchPastedNotSaved));
            return false;
        };
        let content = match &*pasted {
            Pasted::Picture(picture) => Content::Picture {
                png: picture.bytes.clone(),
                width: picture.width,
                height: picture.height,
                name: Pasted::picture_file_name(),
            },
            Pasted::Files(files) => Content::Files(files.clone()),
            Pasted::Text(text) => Content::Text(text.clone()),
        };
        let mut keeping = self.keeping(pasted, into, note, disposition);
        let (tell, ended) = channel();
        keeping.ended = ended;
        let started = Saving::start(
            Arc::new(move || Ok(client.clone())),
            koru_store_core::ids::WorkspaceId::from_uuid(workspace.as_uuid()),
            content,
            keeping.into.clone(),
            move |ended| {
                let _ = tell.send(ended);
            },
        );
        match started {
            Ok(saving) => keeping.saving = Some(saving),
            Err(error) => {
                tracing::warn!(error = %error.kind(), "the Launcher could not save");
                self.refuse_pasted(&keeping.pasted, word(Word::LchPastedNotSaved));
                return false;
            }
        }
        self.wait_for(keeping);
        true
    }

    fn keeping(
        &self,
        pasted: Arc<Pasted>,
        into: PastedUse,
        note: String,
        disposition: Disposition,
    ) -> Keeping {
        let list = self.default_list();
        let mut page = self.task_page(list, None);
        let (into, name) = match into {
            PastedUse::Document { title } => {
                let id = StoreDocument::new();
                let into = Into::Document {
                    id,
                    title: title.clone(),
                };
                (into, title)
            }
            PastedUse::Task { title, due } => {
                let due = due.map(|due| koru_time_zone::to_temporal(due.into()));
                page = self.task_page(list, due.as_ref());
                let into = Into::Task {
                    id: NodeId::new(),
                    title: title.clone(),
                    due,
                    list: list.map(|list| list.to_string()),
                    priority: None,
                };
                (into, title)
            }
            // A chat is opened, not saved: see `carry_out`.
            PastedUse::Files | PastedUse::Chat => {
                let note = (!note.is_empty()).then(|| (NodeId::new(), note));
                (Into::Files { note }, pasted.name())
            }
        };
        Keeping {
            pasted,
            into,
            name,
            place: self.workspace_called(),
            list: (page, self.default_list_name(list)),
            disposition,
            ended: channel().1,
            saving: None,
        }
    }

    fn workspace_called(&self) -> String {
        let Some((_, _, workspaces, Some(here))) = &self.pane_context else {
            return String::new();
        };
        let here = workspaces.iter().find(|workspace| workspace.id == *here);
        here.map_or_else(String::new, |workspace| workspace.name.clone())
    }

    fn wait_for(&mut self, keeping: Keeping) {
        let progress = Progress::Saving {
            title: fill(
                word(Word::LchSavingDocument),
                &[&keeping.name, &keeping.place],
            ),
            detail: String::new(),
        };
        self.each_holding(&keeping.pasted, |launcher| {
            launcher.set_warning(None);
            launcher.set_progress(Some(progress.clone()));
        });
        self.launched.keeping.push(keeping);
    }

    /// Every Launcher here that holds `pasted`: a New Tab, the panel, or the
    /// panel as it was left. `false` when there is none any more.
    fn each_holding(
        &mut self,
        pasted: &Arc<Pasted>,
        mut visit: impl FnMut(&mut SearchSurface),
    ) -> bool {
        let mut found = false;
        let mut check = |launcher: &mut SearchSurface| {
            if launcher.holds(pasted) {
                visit(launcher);
                found = true;
            }
        };
        self.each_tab_mut(|tab| {
            if let TabView::NewTab(page) = &mut tab.view
                && let Some(page) = page.surface_mut()
            {
                check(page);
            }
            false
        });
        let panels = [&mut self.search, &mut self.retained_search];
        panels.into_iter().flatten().for_each(check);
        found
    }

    /// It is somewhere else now: the Launcher it was pasted into lets it go.
    pub(super) fn release_pasted(&mut self, pasted: &Arc<Pasted>) {
        self.each_holding(pasted, |launcher| {
            launcher.set_progress(None);
            launcher.clear_words();
        });
    }

    /// It was not saved, and is still where it was. Said there, or in the
    /// window when that Launcher is gone.
    fn refuse_pasted(&mut self, pasted: &Arc<Pasted>, why: &str) {
        let told = self.each_holding(pasted, |launcher| {
            launcher.set_progress(None);
            launcher.set_warning(Some(why.to_owned()));
        });
        if !told {
            self.say(why.to_owned());
        }
    }

    fn say(&mut self, words: String) {
        let toast = koru_ui::Toast::new(words, None, Instant::now());
        self.toast = Some((toast, ToastPayload::None));
    }

    /// `Esc` while it is being saved. What is on its way may still arrive,
    /// and that is said.
    pub(super) fn stop_keeping(&mut self) {
        let keeping = std::mem::take(&mut self.launched.keeping);
        for one in keeping {
            // The one in front is the one that was stopped.
            let here = match &self.tabs().active_tab().view {
                _ if self.search.is_some() => self.search.as_ref(),
                TabView::NewTab(page) => page.surface(),
                _ => None,
            };
            if !here.is_some_and(|launcher| launcher.holds(&one.pasted)) {
                self.launched.keeping.push(one);
                continue;
            }
            if let Some(saving) = &one.saving {
                saving.stop();
            }
            self.refuse_pasted(&one.pasted, word(Word::LchPastedSavingStopped));
        }
    }

    /// Show what has been saved since the last turn.
    pub(super) fn finish_keeping(&mut self) -> bool {
        let mut changed = false;
        let mut at = 0;
        while let Some(keeping) = self.launched.keeping.get(at) {
            let ended = match keeping.ended.try_recv() {
                Err(TryRecvError::Empty) => {
                    at += 1;
                    continue;
                }
                Ok(ended) => ended,
                Err(TryRecvError::Disconnected) => Err(Failure::Stopped),
            };
            let keeping = self.launched.keeping.remove(at);
            changed = true;
            match ended {
                Ok(saved) => self.show_kept(keeping, saved),
                Err(Failure::Refused(refused)) => {
                    self.refuse_pasted(&keeping.pasted, &refused_words(&refused));
                }
                Err(_) => self.refuse_pasted(&keeping.pasted, word(Word::LchPastedNotSaved)),
            }
        }
        changed
    }

    /// The Store has it: open it, or say where it is.
    fn show_kept(&mut self, keeping: Keeping, saved: Saved) {
        let panel = self.search.as_ref();
        let from_panel = panel.is_some_and(|panel| panel.holds(&keeping.pasted));
        self.release_pasted(&keeping.pasted);
        let refused = refused_words(&saved.refused);
        let more = match refused.as_str() {
            "" => String::new(),
            refused => format!("\n{refused}"),
        };
        if let Into::Document { id, .. } = &keeping.into {
            let shown = PaneRequest::Navigate {
                target: NavigationTarget::Document {
                    document: koru_core::DocumentId::from_uuid(id.as_uuid()),
                    node: None,
                },
                match_text: None,
                disposition: host_disposition(keeping.disposition),
            };
            self.choose(Choice::Ask(shown), keeping.disposition);
            if !refused.is_empty() {
                self.say(refused);
            }
            return;
        }
        if from_panel {
            self.put_search_away();
        }
        if let (Some(document), Some(task)) = (saved.document, saved.task) {
            let document = koru_core::DocumentId::from_uuid(document.as_uuid());
            let (page, list) = keeping.list;
            let node = task.node();
            if keeping.disposition != Disposition::CurrentWindow {
                self.view_added_task(document, node, page);
                return;
            }
            let list = match saved.list {
                Some(_) => list,
                None => word(Word::HomeInbox).to_owned(),
            };
            let words = fill(word(Word::LchTaskSaved), &[&keeping.name, &list]);
            self.offer_saved_task(words + &more, document, node, page, Some(task));
            return;
        }
        let now = Instant::now();
        self.toast = Some(match saved.files.as_slice() {
            [(file, name)] => {
                let words = fill(word(Word::LchFileSaved), &[name, &keeping.place]);
                let (label, payload) = import_notice_action(ImportNoticeTarget::File(*file));
                (
                    koru_ui::Toast::new(words + &more, Some(label), now),
                    payload,
                )
            }
            files => {
                let count = koru_i18n::number::decimal(crate::format::lang(), files.len() as u64);
                let words = fill(word(Word::LchFilesSaved), &[&count, &keeping.place]);
                let toast = koru_ui::Toast::new(words + &more, None, now);
                (toast, ToastPayload::None)
            }
        });
    }
}

/// Why files were not stored, each by name.
fn refused_words(refused: &[ImportWarning]) -> String {
    /// More than this is no longer read.
    const NAMED: usize = 3;
    let words = refused.iter().take(NAMED).map(|warning| {
        let key = warning
            .code
            .and_then(koru_workspace_host::formats::import_warning_key)
            .unwrap_or(Word::ImportWarningFileUnreadable);
        let names: Vec<_> = warning.arguments.iter().map(String::as_str).collect();
        fill(word(key), &names)
    });
    words.collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests;
