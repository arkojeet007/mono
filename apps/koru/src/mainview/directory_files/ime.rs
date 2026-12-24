// SPDX-License-Identifier: MPL-2.0
//! Native IME is opt-in and tied to the focused file-tab instance. Provisional
//! text stays in TextArea's composition overlay, outside save/dirty baselines.
use super::*;
use koru_workspace_host::{ImeTarget, ImeTargetId};
use winit::event::Ime;

// The owner is a tab ID. Reserve a control ID to distinguish it from the
// native Leaf editor's independently assigned owner/control pairs.
const NOTEPAD_CONTROL: u64 = u64::MAX;

impl MainView {
    pub(in crate::mainview) fn directory_ime_target(&self) -> Option<ImeTarget> {
        if self.support.is_some() || self.fab.is_some() || self.explore.has_focus() {
            return None;
        }
        let tab = self.tabs().active_tab();
        let view = tab
            .notepad_view()
            .filter(|view| view.editor_input_active())?;
        Some(ImeTarget {
            id: ImeTargetId {
                owner: tab.id,
                control: NOTEPAD_CONTROL,
            },
            cursor_area: view.ime_cursor_rect(),
        })
    }

    pub(in crate::mainview) fn is_directory_ime_target(target: ImeTargetId) -> bool {
        target.control == NOTEPAD_CONTROL
    }

    pub(in crate::mainview) fn directory_ime(&mut self, target: ImeTargetId, event: &Ime) -> bool {
        // A retired owner may still be asked to cancel its preedit. All other
        // events belong only to the file that currently holds native input.
        if !matches!(event, Ime::Disabled)
            && View::ime_target(self).is_none_or(|current| current.id != target)
        {
            return false;
        }
        self.file_view_mut(target.owner)
            .is_some_and(|view| match event {
                Ime::Preedit(text, _) if !text.is_empty() => view.ime_preedit(text),
                Ime::Commit(text) => view.ime_commit(text),
                Ime::Disabled | Ime::Preedit(_, _) => {
                    let changed = view.is_composing();
                    view.cancel_composition();
                    changed
                }
                Ime::Enabled => false,
            })
    }
}
