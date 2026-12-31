// SPDX-License-Identifier: MPL-2.0

//! **The apps, held to their source**: every non-test file of the app
//! crates that draw (`apps/koru`, without the Lab itself; `apps/koru-document`;
//! `apps/koru-agent`) compiled in as text, and the module lists of the app
//! files that declare children, module by module. A module added to or
//! removed from one of those files fails until it is classified here — a
//! record of its own, folded into another record, or excluded for a stated
//! reason. What an app adds inside a module it already has, and a painter
//! that registers no identity, are the manifest's hand review, not this.
//!
//! App items are mostly `pub(crate)` or private, so the checks here read a
//! declaration whatever its visibility; the crates' checks beside this file
//! still require `pub`.

use super::*;

/// Every non-test source file of the app crates that draw, from the
/// repository root: what the symbol, option and identity checks read. The
/// test-only modules (`#[cfg(test)]` under a name that does not say so) and
/// `mainview/shell_conformance.rs`, which no `mod` line declares, are left
/// out; the manifest lists them.
pub(super) const SOURCES: &[(&str, &str)] = &[
    (
        "apps/koru/src/agent.rs",
        include_str!("../../../../../../../apps/koru/src/agent.rs"),
    ),
    (
        "apps/koru/src/agent/account_admission.rs",
        include_str!("../../../../../../../apps/koru/src/agent/account_admission.rs"),
    ),
    (
        "apps/koru/src/ai_chat_view.rs",
        include_str!("../../../../../../../apps/koru/src/ai_chat_view.rs"),
    ),
    (
        "apps/koru/src/app_menu.rs",
        include_str!("../../../../../../../apps/koru/src/app_menu.rs"),
    ),
    (
        "apps/koru/src/bots/queue/mod.rs",
        include_str!("../../../../../../../apps/koru/src/bots/queue/mod.rs"),
    ),
    (
        "apps/koru/src/bots/queue/actions.rs",
        include_str!("../../../../../../../apps/koru/src/bots/queue/actions.rs"),
    ),
    (
        "apps/koru/src/bots/queue/directory.rs",
        include_str!("../../../../../../../apps/koru/src/bots/queue/directory.rs"),
    ),
    (
        "apps/koru/src/bots/queue/elements.rs",
        include_str!("../../../../../../../apps/koru/src/bots/queue/elements.rs"),
    ),
    (
        "apps/koru/src/bots/queue/elements/history_view.rs",
        include_str!("../../../../../../../apps/koru/src/bots/queue/elements/history_view.rs"),
    ),
    (
        "apps/koru/src/bots/queue/history.rs",
        include_str!("../../../../../../../apps/koru/src/bots/queue/history.rs"),
    ),
    (
        "apps/koru/src/bots/queue/small.rs",
        include_str!("../../../../../../../apps/koru/src/bots/queue/small.rs"),
    ),
    (
        "apps/koru/src/bots/queue/view.rs",
        include_str!("../../../../../../../apps/koru/src/bots/queue/view.rs"),
    ),
    (
        "apps/koru/src/bots/queue/worker.rs",
        include_str!("../../../../../../../apps/koru/src/bots/queue/worker.rs"),
    ),
    (
        "apps/koru/src/bots/roster.rs",
        include_str!("../../../../../../../apps/koru/src/bots/roster.rs"),
    ),
    (
        "apps/koru/src/bots/roster/inbox.rs",
        include_str!("../../../../../../../apps/koru/src/bots/roster/inbox.rs"),
    ),
    (
        "apps/koru/src/bots/roster/new_room.rs",
        include_str!("../../../../../../../apps/koru/src/bots/roster/new_room.rs"),
    ),
    (
        "apps/koru/src/bots/roster/new_room/panel.rs",
        include_str!("../../../../../../../apps/koru/src/bots/roster/new_room/panel.rs"),
    ),
    (
        "apps/koru/src/bots/roster/threads.rs",
        include_str!("../../../../../../../apps/koru/src/bots/roster/threads.rs"),
    ),
    (
        "apps/koru/src/bots/view.rs",
        include_str!("../../../../../../../apps/koru/src/bots/view.rs"),
    ),
    (
        "apps/koru/src/bots/view/assignment.rs",
        include_str!("../../../../../../../apps/koru/src/bots/view/assignment.rs"),
    ),
    (
        "apps/koru/src/bots/view/context_library.rs",
        include_str!("../../../../../../../apps/koru/src/bots/view/context_library.rs"),
    ),
    (
        "apps/koru/src/bots/view/list.rs",
        include_str!("../../../../../../../apps/koru/src/bots/view/list.rs"),
    ),
    (
        "apps/koru/src/bots_hub.rs",
        include_str!("../../../../../../../apps/koru/src/bots_hub.rs"),
    ),
    (
        "apps/koru/src/bots_hub/marks.rs",
        include_str!("../../../../../../../apps/koru/src/bots_hub/marks.rs"),
    ),
    (
        "apps/koru/src/bots_hub/worker.rs",
        include_str!("../../../../../../../apps/koru/src/bots_hub/worker.rs"),
    ),
    (
        "apps/koru/src/bubble.rs",
        include_str!("../../../../../../../apps/koru/src/bubble.rs"),
    ),
    (
        "apps/koru/src/build_stamp.rs",
        include_str!("../../../../../../../apps/koru/src/build_stamp.rs"),
    ),
    (
        "apps/koru/src/canvas_view.rs",
        include_str!("../../../../../../../apps/koru/src/canvas_view.rs"),
    ),
    (
        "apps/koru/src/canvas_view/accessibility.rs",
        include_str!("../../../../../../../apps/koru/src/canvas_view/accessibility.rs"),
    ),
    (
        "apps/koru/src/canvas_view/agents.rs",
        include_str!("../../../../../../../apps/koru/src/canvas_view/agents.rs"),
    ),
    (
        "apps/koru/src/canvas_view/decor.rs",
        include_str!("../../../../../../../apps/koru/src/canvas_view/decor.rs"),
    ),
    (
        "apps/koru/src/canvas_view/dialog.rs",
        include_str!("../../../../../../../apps/koru/src/canvas_view/dialog.rs"),
    ),
    (
        "apps/koru/src/canvas_view/perform.rs",
        include_str!("../../../../../../../apps/koru/src/canvas_view/perform.rs"),
    ),
    (
        "apps/koru/src/chat_diagrams.rs",
        include_str!("../../../../../../../apps/koru/src/chat_diagrams.rs"),
    ),
    (
        "apps/koru/src/console.rs",
        include_str!("../../../../../../../apps/koru/src/console.rs"),
    ),
    (
        "apps/koru/src/diff/mod.rs",
        include_str!("../../../../../../../apps/koru/src/diff/mod.rs"),
    ),
    (
        "apps/koru/src/dock_button.rs",
        include_str!("../../../../../../../apps/koru/src/dock_button.rs"),
    ),
    (
        "apps/koru/src/feedback.rs",
        include_str!("../../../../../../../apps/koru/src/feedback.rs"),
    ),
    (
        "apps/koru/src/feedback/draft.rs",
        include_str!("../../../../../../../apps/koru/src/feedback/draft.rs"),
    ),
    (
        "apps/koru/src/feedback/logs.rs",
        include_str!("../../../../../../../apps/koru/src/feedback/logs.rs"),
    ),
    (
        "apps/koru/src/feedback/outbox.rs",
        include_str!("../../../../../../../apps/koru/src/feedback/outbox.rs"),
    ),
    (
        "apps/koru/src/feedback/submit.rs",
        include_str!("../../../../../../../apps/koru/src/feedback/submit.rs"),
    ),
    (
        "apps/koru/src/format.rs",
        include_str!("../../../../../../../apps/koru/src/format.rs"),
    ),
    (
        "apps/koru/src/global_dictation.rs",
        include_str!("../../../../../../../apps/koru/src/global_dictation.rs"),
    ),
    (
        "apps/koru/src/input_engine.rs",
        include_str!("../../../../../../../apps/koru/src/input_engine.rs"),
    ),
    (
        "apps/koru/src/leaf.rs",
        include_str!("../../../../../../../apps/koru/src/leaf.rs"),
    ),
    (
        "apps/koru/src/main.rs",
        include_str!("../../../../../../../apps/koru/src/main.rs"),
    ),
    (
        "apps/koru/src/mainview/accessibility.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/accessibility.rs"),
    ),
    (
        "apps/koru/src/mainview/accessibility/chrome.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/accessibility/chrome.rs"),
    ),
    (
        "apps/koru/src/mainview/accessibility/commands.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/accessibility/commands.rs"),
    ),
    (
        "apps/koru/src/mainview/accessibility/document.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/accessibility/document.rs"),
    ),
    (
        "apps/koru/src/mainview/accessibility/launcher.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/accessibility/launcher.rs"),
    ),
    (
        "apps/koru/src/mainview/accessibility/menus.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/accessibility/menus.rs"),
    ),
    (
        "apps/koru/src/mainview/accessibility/persistence.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/accessibility/persistence.rs"),
    ),
    (
        "apps/koru/src/mainview/accessibility/place_chooser.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/accessibility/place_chooser.rs"),
    ),
    (
        "apps/koru/src/mainview/accessibility/reminders.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/accessibility/reminders.rs"),
    ),
    (
        "apps/koru/src/mainview/accessibility/viewer.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/accessibility/viewer.rs"),
    ),
    (
        "apps/koru/src/mainview/agent_cli_updates.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/agent_cli_updates.rs"),
    ),
    (
        "apps/koru/src/mainview/agent_install.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/agent_install.rs"),
    ),
    (
        "apps/koru/src/mainview/agent_mcp.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/agent_mcp.rs"),
    ),
    (
        "apps/koru/src/mainview/agent_providers.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/agent_providers.rs"),
    ),
    (
        "apps/koru/src/mainview/assign_observer.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/assign_observer.rs"),
    ),
    (
        "apps/koru/src/mainview/assign_observer/header.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/assign_observer/header.rs"),
    ),
    (
        "apps/koru/src/mainview/assign_observer/transport.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/assign_observer/transport.rs"),
    ),
    (
        "apps/koru/src/mainview/assignment.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/assignment.rs"),
    ),
    (
        "apps/koru/src/mainview/assignment/menu.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/assignment/menu.rs"),
    ),
    (
        "apps/koru/src/mainview/assignment/chat.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/assignment/chat.rs"),
    ),
    (
        "apps/koru/src/mainview/assignment/chat/accessibility.rs",
        include_str!(
            "../../../../../../../apps/koru/src/mainview/assignment/chat/accessibility.rs"
        ),
    ),
    (
        "apps/koru/src/mainview/assignment/chat/artifacts.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/assignment/chat/artifacts.rs"),
    ),
    (
        "apps/koru/src/mainview/assignment/chat/artifacts/access.rs",
        include_str!(
            "../../../../../../../apps/koru/src/mainview/assignment/chat/artifacts/access.rs"
        ),
    ),
    (
        "apps/koru/src/mainview/assignment/chat/artifacts/draw.rs",
        include_str!(
            "../../../../../../../apps/koru/src/mainview/assignment/chat/artifacts/draw.rs"
        ),
    ),
    (
        "apps/koru/src/mainview/assignment/chat/header.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/assignment/chat/header.rs"),
    ),
    (
        "apps/koru/src/mainview/assignment/chat/page.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/assignment/chat/page.rs"),
    ),
    (
        "apps/koru/src/mainview/assignment/chat/page/input.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/assignment/chat/page/input.rs"),
    ),
    (
        "apps/koru/src/mainview/assignment/chat/page/paint.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/assignment/chat/page/paint.rs"),
    ),
    (
        "apps/koru/src/mainview/assignment/chat/page/semantics.rs",
        include_str!(
            "../../../../../../../apps/koru/src/mainview/assignment/chat/page/semantics.rs"
        ),
    ),
    (
        "apps/koru/src/mainview/assignment/chat/rooms.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/assignment/chat/rooms.rs"),
    ),
    (
        "apps/koru/src/mainview/assignment/panel.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/assignment/panel.rs"),
    ),
    (
        "apps/koru/src/mainview/assignment_pills.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/assignment_pills.rs"),
    ),
    (
        "apps/koru/src/mainview/canvas.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/canvas.rs"),
    ),
    (
        "apps/koru/src/mainview/canvas/wire.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/canvas/wire.rs"),
    ),
    (
        "apps/koru/src/mainview/canvas_chain.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/canvas_chain.rs"),
    ),
    (
        "apps/koru/src/mainview/canvas_runs.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/canvas_runs.rs"),
    ),
    (
        "apps/koru/src/mainview/chat_requests.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/chat_requests.rs"),
    ),
    (
        "apps/koru/src/mainview/chat_status.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/chat_status.rs"),
    ),
    (
        "apps/koru/src/mainview/chats_window.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/chats_window.rs"),
    ),
    (
        "apps/koru/src/mainview/chats_window/accessibility.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/chats_window/accessibility.rs"),
    ),
    (
        "apps/koru/src/mainview/chats_window/compact.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/chats_window/compact.rs"),
    ),
    (
        "apps/koru/src/mainview/chats_window/interaction.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/chats_window/interaction.rs"),
    ),
    (
        "apps/koru/src/mainview/chats_window/panel.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/chats_window/panel.rs"),
    ),
    (
        "apps/koru/src/mainview/chats_window/voice.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/chats_window/voice.rs"),
    ),
    (
        "apps/koru/src/mainview/chrome_debug.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/chrome_debug.rs"),
    ),
    (
        "apps/koru/src/mainview/chrome_focus.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/chrome_focus.rs"),
    ),
    (
        "apps/koru/src/mainview/closed_tabs.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/closed_tabs.rs"),
    ),
    (
        "apps/koru/src/mainview/cloud_setup.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/cloud_setup.rs"),
    ),
    (
        "apps/koru/src/mainview/cloud_sync.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/cloud_sync.rs"),
    ),
    (
        "apps/koru/src/mainview/context_menu.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/context_menu.rs"),
    ),
    (
        "apps/koru/src/mainview/delegate.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/delegate.rs"),
    ),
    (
        "apps/koru/src/mainview/delegate/job.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/delegate/job.rs"),
    ),
    (
        "apps/koru/src/mainview/delegate/modal.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/delegate/modal.rs"),
    ),
    (
        "apps/koru/src/mainview/delegate/modal/models.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/delegate/modal/models.rs"),
    ),
    (
        "apps/koru/src/mainview/delegate/modal/readiness.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/delegate/modal/readiness.rs"),
    ),
    (
        "apps/koru/src/mainview/delegate/modal/repeat.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/delegate/modal/repeat.rs"),
    ),
    (
        "apps/koru/src/mainview/delegate/paint.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/delegate/paint.rs"),
    ),
    (
        "apps/koru/src/mainview/delegate/pills.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/delegate/pills.rs"),
    ),
    (
        "apps/koru/src/mainview/delegate/world.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/delegate/world.rs"),
    ),
    (
        "apps/koru/src/mainview/dictation.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/dictation.rs"),
    ),
    (
        "apps/koru/src/mainview/dictation/chat.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/dictation/chat.rs"),
    ),
    (
        "apps/koru/src/mainview/directory_file_close.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/directory_file_close.rs"),
    ),
    (
        "apps/koru/src/mainview/directory_file_close/accessibility.rs",
        include_str!(
            "../../../../../../../apps/koru/src/mainview/directory_file_close/accessibility.rs"
        ),
    ),
    (
        "apps/koru/src/mainview/directory_file_close/state.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/directory_file_close/state.rs"),
    ),
    (
        "apps/koru/src/mainview/directory_files.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/directory_files.rs"),
    ),
    (
        "apps/koru/src/mainview/directory_files/ime.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/directory_files/ime.rs"),
    ),
    (
        "apps/koru/src/mainview/directory_mutations.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/directory_mutations.rs"),
    ),
    (
        "apps/koru/src/mainview/directory_mutations/accessibility.rs",
        include_str!(
            "../../../../../../../apps/koru/src/mainview/directory_mutations/accessibility.rs"
        ),
    ),
    (
        "apps/koru/src/mainview/directory_removal.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/directory_removal.rs"),
    ),
    (
        "apps/koru/src/mainview/directory_removal/receipt.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/directory_removal/receipt.rs"),
    ),
    (
        "apps/koru/src/mainview/directory_roots.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/directory_roots.rs"),
    ),
    (
        "apps/koru/src/mainview/directory_roots/accessibility.rs",
        include_str!(
            "../../../../../../../apps/koru/src/mainview/directory_roots/accessibility.rs"
        ),
    ),
    (
        "apps/koru/src/mainview/directory_roots/generation.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/directory_roots/generation.rs"),
    ),
    (
        "apps/koru/src/mainview/directory_roots/pages.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/directory_roots/pages.rs"),
    ),
    (
        "apps/koru/src/mainview/dock.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/dock.rs"),
    ),
    (
        "apps/koru/src/mainview/document_appearance.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/document_appearance.rs"),
    ),
    (
        "apps/koru/src/mainview/draw.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/draw.rs"),
    ),
    (
        "apps/koru/src/mainview/error_dialog.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/error_dialog.rs"),
    ),
    (
        "apps/koru/src/mainview/file_images.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/file_images.rs"),
    ),
    (
        "apps/koru/src/mainview/file_paste.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/file_paste.rs"),
    ),
    (
        "apps/koru/src/mainview/file_preview.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/file_preview.rs"),
    ),
    (
        "apps/koru/src/mainview/files_reader.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/files_reader.rs"),
    ),
    (
        "apps/koru/src/mainview/font_picker.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/font_picker.rs"),
    ),
    (
        "apps/koru/src/mainview/help_menu.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/help_menu.rs"),
    ),
    (
        "apps/koru/src/mainview/history.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/history.rs"),
    ),
    (
        "apps/koru/src/mainview/icon_action.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/icon_action.rs"),
    ),
    (
        "apps/koru/src/mainview/import_dialog.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/import_dialog.rs"),
    ),
    (
        "apps/koru/src/mainview/keys.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/keys.rs"),
    ),
    (
        "apps/koru/src/mainview/launcher.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/launcher.rs"),
    ),
    (
        "apps/koru/src/mainview/layout.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/layout.rs"),
    ),
    (
        "apps/koru/src/mainview/link_device.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/link_device.rs"),
    ),
    (
        "apps/koru/src/mainview/linked_devices.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/linked_devices.rs"),
    ),
    (
        "apps/koru/src/mainview/mini_app.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/mini_app.rs"),
    ),
    (
        "apps/koru/src/mainview/mini_app_artifacts.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/mini_app_artifacts.rs"),
    ),
    (
        "apps/koru/src/mainview/mini_app_pins.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/mini_app_pins.rs"),
    ),
    (
        "apps/koru/src/mainview/bot_queue.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/bot_queue.rs"),
    ),
    (
        "apps/koru/src/mainview/mod.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/mod.rs"),
    ),
    (
        "apps/koru/src/mainview/move_to.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/move_to.rs"),
    ),
    (
        "apps/koru/src/mainview/nav.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/nav.rs"),
    ),
    (
        "apps/koru/src/mainview/nav_debug.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/nav_debug.rs"),
    ),
    (
        "apps/koru/src/mainview/new_document.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/new_document.rs"),
    ),
    (
        "apps/koru/src/mainview/new_list.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/new_list.rs"),
    ),
    (
        "apps/koru/src/mainview/open.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/open.rs"),
    ),
    (
        "apps/koru/src/mainview/panes.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/panes.rs"),
    ),
    (
        "apps/koru/src/mainview/place_chooser.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/place_chooser.rs"),
    ),
    (
        "apps/koru/src/mainview/profile_probe.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/profile_probe.rs"),
    ),
    (
        "apps/koru/src/mainview/profile_wait.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/profile_wait.rs"),
    ),
    (
        "apps/koru/src/mainview/quick_switch.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/quick_switch.rs"),
    ),
    (
        "apps/koru/src/mainview/rail_overflow.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/rail_overflow.rs"),
    ),
    (
        "apps/koru/src/mainview/reader_offer.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/reader_offer.rs"),
    ),
    (
        "apps/koru/src/mainview/recording.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/recording.rs"),
    ),
    (
        "apps/koru/src/mainview/recording/modal.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/recording/modal.rs"),
    ),
    (
        "apps/koru/src/mainview/recording/paint.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/recording/paint.rs"),
    ),
    (
        "apps/koru/src/mainview/recording/telemetry.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/recording/telemetry.rs"),
    ),
    (
        "apps/koru/src/mainview/reminder_creation.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/reminder_creation.rs"),
    ),
    (
        "apps/koru/src/mainview/reminder_management.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/reminder_management.rs"),
    ),
    (
        "apps/koru/src/mainview/reminder_shell.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/reminder_shell.rs"),
    ),
    (
        "apps/koru/src/mainview/reminders.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/reminders.rs"),
    ),
    (
        "apps/koru/src/mainview/reminders_view.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/reminders_view.rs"),
    ),
    (
        "apps/koru/src/mainview/routing.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/routing.rs"),
    ),
    (
        "apps/koru/src/mainview/run_trash.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/run_trash.rs"),
    ),
    (
        "apps/koru/src/mainview/runs.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/runs.rs"),
    ),
    (
        "apps/koru/src/mainview/schedules.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/schedules.rs"),
    ),
    (
        "apps/koru/src/mainview/session.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/session.rs"),
    ),
    (
        "apps/koru/src/mainview/session_backend.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/session_backend.rs"),
    ),
    (
        "apps/koru/src/mainview/session_lanes.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/session_lanes.rs"),
    ),
    (
        "apps/koru/src/mainview/snapshot_prompt.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/snapshot_prompt.rs"),
    ),
    (
        "apps/koru/src/mainview/tab.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/tab.rs"),
    ),
    (
        "apps/koru/src/mainview/tab_rules.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/tab_rules.rs"),
    ),
    (
        "apps/koru/src/mainview/task_events.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/task_events.rs"),
    ),
    (
        "apps/koru/src/mainview/taskcounts.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/taskcounts.rs"),
    ),
    (
        "apps/koru/src/mainview/tasks.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/tasks.rs"),
    ),
    (
        "apps/koru/src/mainview/terminal_look.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/terminal_look.rs"),
    ),
    (
        "apps/koru/src/mainview/trash.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/trash.rs"),
    ),
    (
        "apps/koru/src/mainview/update_ui.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/update_ui.rs"),
    ),
    (
        "apps/koru/src/mainview/welcome_progress.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/welcome_progress.rs"),
    ),
    (
        "apps/koru/src/mainview/workspace_controller.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/workspace_controller.rs"),
    ),
    (
        "apps/koru/src/mainview/workspace_icon.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/workspace_icon.rs"),
    ),
    (
        "apps/koru/src/mainview/workspace_menu.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/workspace_menu.rs"),
    ),
    (
        "apps/koru/src/mainview/workspace_rename.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/workspace_rename.rs"),
    ),
    (
        "apps/koru/src/mainview/zoomlabel.rs",
        include_str!("../../../../../../../apps/koru/src/mainview/zoomlabel.rs"),
    ),
    (
        "apps/koru/src/manage.rs",
        include_str!("../../../../../../../apps/koru/src/manage.rs"),
    ),
    (
        "apps/koru/src/manage/accessibility.rs",
        include_str!("../../../../../../../apps/koru/src/manage/accessibility.rs"),
    ),
    (
        "apps/koru/src/manage/cloud.rs",
        include_str!("../../../../../../../apps/koru/src/manage/cloud.rs"),
    ),
    (
        "apps/koru/src/manage/cloud/copy.rs",
        include_str!("../../../../../../../apps/koru/src/manage/cloud/copy.rs"),
    ),
    (
        "apps/koru/src/manage/cloud/inventory.rs",
        include_str!("../../../../../../../apps/koru/src/manage/cloud/inventory.rs"),
    ),
    (
        "apps/koru/src/manage/cloud/progress.rs",
        include_str!("../../../../../../../apps/koru/src/manage/cloud/progress.rs"),
    ),
    (
        "apps/koru/src/manage/devices.rs",
        include_str!("../../../../../../../apps/koru/src/manage/devices.rs"),
    ),
    (
        "apps/koru/src/manage/devices/history.rs",
        include_str!("../../../../../../../apps/koru/src/manage/devices/history.rs"),
    ),
    (
        "apps/koru/src/manage/dialogs.rs",
        include_str!("../../../../../../../apps/koru/src/manage/dialogs.rs"),
    ),
    (
        "apps/koru/src/manage/nav.rs",
        include_str!("../../../../../../../apps/koru/src/manage/nav.rs"),
    ),
    (
        "apps/koru/src/manage/new_profile.rs",
        include_str!("../../../../../../../apps/koru/src/manage/new_profile.rs"),
    ),
    (
        "apps/koru/src/manage/page.rs",
        include_str!("../../../../../../../apps/koru/src/manage/page.rs"),
    ),
    (
        "apps/koru/src/manage/profile_page.rs",
        include_str!("../../../../../../../apps/koru/src/manage/profile_page.rs"),
    ),
    (
        "apps/koru/src/manage/profile_tabs.rs",
        include_str!("../../../../../../../apps/koru/src/manage/profile_tabs.rs"),
    ),
    (
        "apps/koru/src/manage/profile_page/paint.rs",
        include_str!("../../../../../../../apps/koru/src/manage/profile_page/paint.rs"),
    ),
    (
        "apps/koru/src/manage/profiles.rs",
        include_str!("../../../../../../../apps/koru/src/manage/profiles.rs"),
    ),
    (
        "apps/koru/src/manage/profiles/attach.rs",
        include_str!("../../../../../../../apps/koru/src/manage/profiles/attach.rs"),
    ),
    (
        "apps/koru/src/manage/profiles/cloud.rs",
        include_str!("../../../../../../../apps/koru/src/manage/profiles/cloud.rs"),
    ),
    (
        "apps/koru/src/manage/profiles/cloud/inspection.rs",
        include_str!("../../../../../../../apps/koru/src/manage/profiles/cloud/inspection.rs"),
    ),
    (
        "apps/koru/src/manage/profiles/cloud/inventory.rs",
        include_str!("../../../../../../../apps/koru/src/manage/profiles/cloud/inventory.rs"),
    ),
    (
        "apps/koru/src/manage/profiles/cloud/storage.rs",
        include_str!("../../../../../../../apps/koru/src/manage/profiles/cloud/storage.rs"),
    ),
    (
        "apps/koru/src/manage/profiles/creation.rs",
        include_str!("../../../../../../../apps/koru/src/manage/profiles/creation.rs"),
    ),
    (
        "apps/koru/src/manage/profiles/effect.rs",
        include_str!("../../../../../../../apps/koru/src/manage/profiles/effect.rs"),
    ),
    (
        "apps/koru/src/manage/profiles/inline_connect.rs",
        include_str!("../../../../../../../apps/koru/src/manage/profiles/inline_connect.rs"),
    ),
    (
        "apps/koru/src/manage/profiles/intent.rs",
        include_str!("../../../../../../../apps/koru/src/manage/profiles/intent.rs"),
    ),
    (
        "apps/koru/src/manage/profiles/progress.rs",
        include_str!("../../../../../../../apps/koru/src/manage/profiles/progress.rs"),
    ),
    (
        "apps/koru/src/manage/profiles/removal.rs",
        include_str!("../../../../../../../apps/koru/src/manage/profiles/removal.rs"),
    ),
    (
        "apps/koru/src/manage/profiles/results.rs",
        include_str!("../../../../../../../apps/koru/src/manage/profiles/results.rs"),
    ),
    (
        "apps/koru/src/manage/profiles/scopes.rs",
        include_str!("../../../../../../../apps/koru/src/manage/profiles/scopes.rs"),
    ),
    (
        "apps/koru/src/manage/profiles/surface.rs",
        include_str!("../../../../../../../apps/koru/src/manage/profiles/surface.rs"),
    ),
    (
        "apps/koru/src/manage/profiles/sync_modes.rs",
        include_str!("../../../../../../../apps/koru/src/manage/profiles/sync_modes.rs"),
    ),
    (
        "apps/koru/src/manage/recovery.rs",
        include_str!("../../../../../../../apps/koru/src/manage/recovery.rs"),
    ),
    (
        "apps/koru/src/manage/sign_in.rs",
        include_str!("../../../../../../../apps/koru/src/manage/sign_in.rs"),
    ),
    (
        "apps/koru/src/manage/sync_modes.rs",
        include_str!("../../../../../../../apps/koru/src/manage/sync_modes.rs"),
    ),
    (
        "apps/koru/src/manage/workspaces.rs",
        include_str!("../../../../../../../apps/koru/src/manage/workspaces.rs"),
    ),
    (
        "apps/koru/src/manager_view.rs",
        include_str!("../../../../../../../apps/koru/src/manager_view.rs"),
    ),
    (
        "apps/koru/src/mini_app.rs",
        include_str!("../../../../../../../apps/koru/src/mini_app.rs"),
    ),
    (
        "apps/koru/src/notepad_view.rs",
        include_str!("../../../../../../../apps/koru/src/notepad_view.rs"),
    ),
    (
        "apps/koru/src/notepad_view/accessibility.rs",
        include_str!("../../../../../../../apps/koru/src/notepad_view/accessibility.rs"),
    ),
    (
        "apps/koru/src/notepad_view/formatted.rs",
        include_str!("../../../../../../../apps/koru/src/notepad_view/formatted.rs"),
    ),
    (
        "apps/koru/src/notepad_view/preview.rs",
        include_str!("../../../../../../../apps/koru/src/notepad_view/preview.rs"),
    ),
    (
        "apps/koru/src/notepad_view/status.rs",
        include_str!("../../../../../../../apps/koru/src/notepad_view/status.rs"),
    ),
    (
        "apps/koru/src/notepad_view/rename.rs",
        include_str!("../../../../../../../apps/koru/src/notepad_view/rename.rs"),
    ),
    (
        "apps/koru/src/notepad_view/state.rs",
        include_str!("../../../../../../../apps/koru/src/notepad_view/state.rs"),
    ),
    (
        "apps/koru/src/notepad_view/text_access.rs",
        include_str!("../../../../../../../apps/koru/src/notepad_view/text_access.rs"),
    ),
    (
        "apps/koru/src/ocr_view.rs",
        include_str!("../../../../../../../apps/koru/src/ocr_view.rs"),
    ),
    (
        "apps/koru/src/library_page.rs",
        include_str!("../../../../../../../apps/koru/src/library_page.rs"),
    ),
    (
        "apps/koru/src/mini_app/artifact.rs",
        include_str!("../../../../../../../apps/koru/src/mini_app/artifact.rs"),
    ),
    (
        "apps/koru/src/mini_app/chrome.rs",
        include_str!("../../../../../../../apps/koru/src/mini_app/chrome.rs"),
    ),
    (
        "apps/koru/src/mini_app/composition.rs",
        include_str!("../../../../../../../apps/koru/src/mini_app/composition.rs"),
    ),
    (
        "apps/koru/src/mini_app/declaration.rs",
        include_str!("../../../../../../../apps/koru/src/mini_app/declaration.rs"),
    ),
    (
        "apps/koru/src/mini_app/pin.rs",
        include_str!("../../../../../../../apps/koru/src/mini_app/pin.rs"),
    ),
    (
        "apps/koru/src/mini_app/refinement.rs",
        include_str!("../../../../../../../apps/koru/src/mini_app/refinement.rs"),
    ),
    (
        "apps/koru/src/panes/context.rs",
        include_str!("../../../../../../../apps/koru/src/panes/context.rs"),
    ),
    (
        "apps/koru/src/panes/directory_tree.rs",
        include_str!("../../../../../../../apps/koru/src/panes/directory_tree.rs"),
    ),
    (
        "apps/koru/src/panes/explore.rs",
        include_str!("../../../../../../../apps/koru/src/panes/explore.rs"),
    ),
    (
        "apps/koru/src/panes/explore/accessibility.rs",
        include_str!("../../../../../../../apps/koru/src/panes/explore/accessibility.rs"),
    ),
    (
        "apps/koru/src/panes/explore/accessibility/chats.rs",
        include_str!("../../../../../../../apps/koru/src/panes/explore/accessibility/chats.rs"),
    ),
    (
        "apps/koru/src/panes/explore/actions.rs",
        include_str!("../../../../../../../apps/koru/src/panes/explore/actions.rs"),
    ),
    (
        "apps/koru/src/panes/explore/apps_rail_drag.rs",
        include_str!("../../../../../../../apps/koru/src/panes/explore/apps_rail_drag.rs"),
    ),
    (
        "apps/koru/src/panes/explore/apps_rail_drag/workspaces.rs",
        include_str!(
            "../../../../../../../apps/koru/src/panes/explore/apps_rail_drag/workspaces.rs"
        ),
    ),
    (
        "apps/koru/src/panes/explore/apps_rail_elements.rs",
        include_str!("../../../../../../../apps/koru/src/panes/explore/apps_rail_elements.rs"),
    ),
    (
        "apps/koru/src/panes/explore/canvases.rs",
        include_str!("../../../../../../../apps/koru/src/panes/explore/canvases.rs"),
    ),
    (
        "apps/koru/src/panes/explore/heading_elements.rs",
        include_str!("../../../../../../../apps/koru/src/panes/explore/heading_elements.rs"),
    ),
    (
        "apps/koru/src/panes/explore/help.rs",
        include_str!("../../../../../../../apps/koru/src/panes/explore/help.rs"),
    ),
    (
        "apps/koru/src/panes/explore/help/flyout.rs",
        include_str!("../../../../../../../apps/koru/src/panes/explore/help/flyout.rs"),
    ),
    (
        "apps/koru/src/panes/explore/home_nav.rs",
        include_str!("../../../../../../../apps/koru/src/panes/explore/home_nav.rs"),
    ),
    (
        "apps/koru/src/panes/explore/organization_sync.rs",
        include_str!("../../../../../../../apps/koru/src/panes/explore/organization_sync.rs"),
    ),
    (
        "apps/koru/src/panes/explore/quick_filter.rs",
        include_str!("../../../../../../../apps/koru/src/panes/explore/quick_filter.rs"),
    ),
    (
        "apps/koru/src/panes/explore/popover_elements.rs",
        include_str!("../../../../../../../apps/koru/src/panes/explore/popover_elements.rs"),
    ),
    (
        "apps/koru/src/panes/explore/popover_elements/profiles.rs",
        include_str!(
            "../../../../../../../apps/koru/src/panes/explore/popover_elements/profiles.rs"
        ),
    ),
    (
        "apps/koru/src/panes/explore/rail.rs",
        include_str!("../../../../../../../apps/koru/src/panes/explore/rail.rs"),
    ),
    (
        "apps/koru/src/panes/explore/rail/accessibility.rs",
        include_str!("../../../../../../../apps/koru/src/panes/explore/rail/accessibility.rs"),
    ),
    (
        "apps/koru/src/panes/explore/rail_overflow.rs",
        include_str!("../../../../../../../apps/koru/src/panes/explore/rail_overflow.rs"),
    ),
    (
        "apps/koru/src/panes/explore/slides.rs",
        include_str!("../../../../../../../apps/koru/src/panes/explore/slides.rs"),
    ),
    (
        "apps/koru/src/panes/explore/workspace_menu_elements.rs",
        include_str!("../../../../../../../apps/koru/src/panes/explore/workspace_menu_elements.rs"),
    ),
    (
        "apps/koru/src/panes/fold.rs",
        include_str!("../../../../../../../apps/koru/src/panes/fold.rs"),
    ),
    (
        "apps/koru/src/panes/home/mod.rs",
        include_str!("../../../../../../../apps/koru/src/panes/home/mod.rs"),
    ),
    (
        "apps/koru/src/panes/mod.rs",
        include_str!("../../../../../../../apps/koru/src/panes/mod.rs"),
    ),
    (
        "apps/koru/src/panes/sidebar/apps_rail.rs",
        include_str!("../../../../../../../apps/koru/src/panes/sidebar/apps_rail.rs"),
    ),
    (
        "apps/koru/src/panes/sidebar/mod.rs",
        include_str!("../../../../../../../apps/koru/src/panes/sidebar/mod.rs"),
    ),
    (
        "apps/koru/src/panes/sidebar/rail_elements.rs",
        include_str!("../../../../../../../apps/koru/src/panes/sidebar/rail_elements.rs"),
    ),
    (
        "apps/koru/src/panes/sidebar/rail_order.rs",
        include_str!("../../../../../../../apps/koru/src/panes/sidebar/rail_order.rs"),
    ),
    (
        "apps/koru/src/reminder_settings.rs",
        include_str!("../../../../../../../apps/koru/src/reminder_settings.rs"),
    ),
    (
        "apps/koru/src/reopen_claim.rs",
        include_str!("../../../../../../../apps/koru/src/reopen_claim.rs"),
    ),
    (
        "apps/koru/src/result_document.rs",
        include_str!("../../../../../../../apps/koru/src/result_document.rs"),
    ),
    (
        "apps/koru/src/result_view.rs",
        include_str!("../../../../../../../apps/koru/src/result_view.rs"),
    ),
    (
        "apps/koru/src/run_view.rs",
        include_str!("../../../../../../../apps/koru/src/run_view.rs"),
    ),
    (
        "apps/koru/src/schedule_index.rs",
        include_str!("../../../../../../../apps/koru/src/schedule_index.rs"),
    ),
    (
        "apps/koru/src/schedule_words.rs",
        include_str!("../../../../../../../apps/koru/src/schedule_words.rs"),
    ),
    (
        "apps/koru/src/search.rs",
        include_str!("../../../../../../../apps/koru/src/search.rs"),
    ),
    (
        "apps/koru/src/session_offer.rs",
        include_str!("../../../../../../../apps/koru/src/session_offer.rs"),
    ),
    (
        "apps/koru/src/session_tab.rs",
        include_str!("../../../../../../../apps/koru/src/session_tab.rs"),
    ),
    (
        "apps/koru/src/settings_view.rs",
        include_str!("../../../../../../../apps/koru/src/settings_view.rs"),
    ),
    (
        "apps/koru/src/settings_view/reader_link.rs",
        include_str!("../../../../../../../apps/koru/src/settings_view/reader_link.rs"),
    ),
    (
        "apps/koru/src/settings_view/reminders.rs",
        include_str!("../../../../../../../apps/koru/src/settings_view/reminders.rs"),
    ),
    (
        "apps/koru/src/socials_view.rs",
        include_str!("../../../../../../../apps/koru/src/socials_view.rs"),
    ),
    (
        "apps/koru/src/support/fab.rs",
        include_str!("../../../../../../../apps/koru/src/support/fab.rs"),
    ),
    (
        "apps/koru/src/support/mod.rs",
        include_str!("../../../../../../../apps/koru/src/support/mod.rs"),
    ),
    (
        "apps/koru/src/support/session.rs",
        include_str!("../../../../../../../apps/koru/src/support/session.rs"),
    ),
    (
        "apps/koru/src/support/surface.rs",
        include_str!("../../../../../../../apps/koru/src/support/surface.rs"),
    ),
    (
        "apps/koru/src/support/url.rs",
        include_str!("../../../../../../../apps/koru/src/support/url.rs"),
    ),
    (
        "apps/koru/src/support/view.rs",
        include_str!("../../../../../../../apps/koru/src/support/view.rs"),
    ),
    (
        "apps/koru/src/task_pane.rs",
        include_str!("../../../../../../../apps/koru/src/task_pane.rs"),
    ),
    (
        "apps/koru/src/taskbar.rs",
        include_str!("../../../../../../../apps/koru/src/taskbar.rs"),
    ),
    (
        "apps/koru/src/tasks.rs",
        include_str!("../../../../../../../apps/koru/src/tasks.rs"),
    ),
    (
        "apps/koru/src/tasks_view/accessibility.rs",
        include_str!("../../../../../../../apps/koru/src/tasks_view/accessibility.rs"),
    ),
    (
        "apps/koru/src/tasks_view/body.rs",
        include_str!("../../../../../../../apps/koru/src/tasks_view/body.rs"),
    ),
    (
        "apps/koru/src/tasks_view/capture.rs",
        include_str!("../../../../../../../apps/koru/src/tasks_view/capture.rs"),
    ),
    (
        "apps/koru/src/tasks_view/draw.rs",
        include_str!("../../../../../../../apps/koru/src/tasks_view/draw.rs"),
    ),
    (
        "apps/koru/src/tasks_view/echo.rs",
        include_str!("../../../../../../../apps/koru/src/tasks_view/echo.rs"),
    ),
    (
        "apps/koru/src/tasks_view/heading.rs",
        include_str!("../../../../../../../apps/koru/src/tasks_view/heading.rs"),
    ),
    (
        "apps/koru/src/tasks_view/landing.rs",
        include_str!("../../../../../../../apps/koru/src/tasks_view/landing.rs"),
    ),
    (
        "apps/koru/src/tasks_view/menu.rs",
        include_str!("../../../../../../../apps/koru/src/tasks_view/menu.rs"),
    ),
    (
        "apps/koru/src/tasks_view/mod.rs",
        include_str!("../../../../../../../apps/koru/src/tasks_view/mod.rs"),
    ),
    (
        "apps/koru/src/tasks_view/pickers.rs",
        include_str!("../../../../../../../apps/koru/src/tasks_view/pickers.rs"),
    ),
    (
        "apps/koru/src/tasks_view/query.rs",
        include_str!("../../../../../../../apps/koru/src/tasks_view/query.rs"),
    ),
    (
        "apps/koru/src/tasks_view/rank.rs",
        include_str!("../../../../../../../apps/koru/src/tasks_view/rank.rs"),
    ),
    (
        "apps/koru/src/tasks_view/row.rs",
        include_str!("../../../../../../../apps/koru/src/tasks_view/row.rs"),
    ),
    (
        "apps/koru/src/tasks_view/states.rs",
        include_str!("../../../../../../../apps/koru/src/tasks_view/states.rs"),
    ),
    (
        "apps/koru/src/tasks_view/view.rs",
        include_str!("../../../../../../../apps/koru/src/tasks_view/view.rs"),
    ),
    (
        "apps/koru/src/terminal_prefs.rs",
        include_str!("../../../../../../../apps/koru/src/terminal_prefs.rs"),
    ),
    (
        "apps/koru/src/trash/draw.rs",
        include_str!("../../../../../../../apps/koru/src/trash/draw.rs"),
    ),
    (
        "apps/koru/src/trash/menu.rs",
        include_str!("../../../../../../../apps/koru/src/trash/menu.rs"),
    ),
    (
        "apps/koru/src/trash/mod.rs",
        include_str!("../../../../../../../apps/koru/src/trash/mod.rs"),
    ),
    (
        "apps/koru/src/trash/view.rs",
        include_str!("../../../../../../../apps/koru/src/trash/view.rs"),
    ),
    (
        "apps/koru/src/website.rs",
        include_str!("../../../../../../../apps/koru/src/website.rs"),
    ),
    (
        "apps/koru/src/welcome/build.rs",
        include_str!("../../../../../../../apps/koru/src/welcome/build.rs"),
    ),
    (
        "apps/koru/src/welcome/draw.rs",
        include_str!("../../../../../../../apps/koru/src/welcome/draw.rs"),
    ),
    (
        "apps/koru/src/welcome/hints.rs",
        include_str!("../../../../../../../apps/koru/src/welcome/hints.rs"),
    ),
    (
        "apps/koru/src/welcome/layout.rs",
        include_str!("../../../../../../../apps/koru/src/welcome/layout.rs"),
    ),
    (
        "apps/koru/src/welcome/mcp.rs",
        include_str!("../../../../../../../apps/koru/src/welcome/mcp.rs"),
    ),
    (
        "apps/koru/src/welcome/mod.rs",
        include_str!("../../../../../../../apps/koru/src/welcome/mod.rs"),
    ),
    (
        "apps/koru/src/welcome/rows.rs",
        include_str!("../../../../../../../apps/koru/src/welcome/rows.rs"),
    ),
    (
        "apps/koru/src/whatsnew.rs",
        include_str!("../../../../../../../apps/koru/src/whatsnew.rs"),
    ),
    (
        "apps/koru-document/src/blockmenu.rs",
        include_str!("../../../../../../../apps/koru-document/src/blockmenu.rs"),
    ),
    (
        "apps/koru-document/src/bubble.rs",
        include_str!("../../../../../../../apps/koru-document/src/bubble.rs"),
    ),
    (
        "apps/koru-document/src/caption.rs",
        include_str!("../../../../../../../apps/koru-document/src/caption.rs"),
    ),
    (
        "apps/koru-document/src/context_menu.rs",
        include_str!("../../../../../../../apps/koru-document/src/context_menu.rs"),
    ),
    (
        "apps/koru-document/src/diagrams.rs",
        include_str!("../../../../../../../apps/koru-document/src/diagrams.rs"),
    ),
    (
        "apps/koru-document/src/docview.rs",
        include_str!("../../../../../../../apps/koru-document/src/docview.rs"),
    ),
    (
        "apps/koru-document/src/draw.rs",
        include_str!("../../../../../../../apps/koru-document/src/draw.rs"),
    ),
    (
        "apps/koru-document/src/lib.rs",
        include_str!("../../../../../../../apps/koru-document/src/lib.rs"),
    ),
    (
        "apps/koru-document/src/main.rs",
        include_str!("../../../../../../../apps/koru-document/src/main.rs"),
    ),
    (
        "apps/koru-document/src/menu.rs",
        include_str!("../../../../../../../apps/koru-document/src/menu.rs"),
    ),
    (
        "apps/koru-document/src/page_menu.rs",
        include_str!("../../../../../../../apps/koru-document/src/page_menu.rs"),
    ),
    (
        "apps/koru-document/src/search.rs",
        include_str!("../../../../../../../apps/koru-document/src/search.rs"),
    ),
    (
        "apps/koru-document/src/spelling.rs",
        include_str!("../../../../../../../apps/koru-document/src/spelling.rs"),
    ),
    (
        "apps/koru-document/src/structure.rs",
        include_str!("../../../../../../../apps/koru-document/src/structure.rs"),
    ),
    (
        "apps/koru-document/src/view.rs",
        include_str!("../../../../../../../apps/koru-document/src/view.rs"),
    ),
    (
        "apps/koru-document/src/window_menu.rs",
        include_str!("../../../../../../../apps/koru-document/src/window_menu.rs"),
    ),
    (
        "apps/koru-agent/src/account.rs",
        include_str!("../../../../../../../apps/koru-agent/src/account.rs"),
    ),
    (
        "apps/koru-agent/src/account/cloud_sync.rs",
        include_str!("../../../../../../../apps/koru-agent/src/account/cloud_sync.rs"),
    ),
    (
        "apps/koru-agent/src/account/delivery.rs",
        include_str!("../../../../../../../apps/koru-agent/src/account/delivery.rs"),
    ),
    (
        "apps/koru-agent/src/account/inventory.rs",
        include_str!("../../../../../../../apps/koru-agent/src/account/inventory.rs"),
    ),
    (
        "apps/koru-agent/src/app.rs",
        include_str!("../../../../../../../apps/koru-agent/src/app.rs"),
    ),
    (
        "apps/koru-agent/src/build_stamp.rs",
        include_str!("../../../../../../../apps/koru-agent/src/build_stamp.rs"),
    ),
    (
        "apps/koru-agent/src/cli.rs",
        include_str!("../../../../../../../apps/koru-agent/src/cli.rs"),
    ),
    (
        "apps/koru-agent/src/cli_updates.rs",
        include_str!("../../../../../../../apps/koru-agent/src/cli_updates.rs"),
    ),
    (
        "apps/koru-agent/src/client.rs",
        include_str!("../../../../../../../apps/koru-agent/src/client.rs"),
    ),
    (
        "apps/koru-agent/src/cloud_host.rs",
        include_str!("../../../../../../../apps/koru-agent/src/cloud_host.rs"),
    ),
    (
        "apps/koru-agent/src/cloud_reconcile.rs",
        include_str!("../../../../../../../apps/koru-agent/src/cloud_reconcile.rs"),
    ),
    (
        "apps/koru-agent/src/cloud_host/inspection.rs",
        include_str!("../../../../../../../apps/koru-agent/src/cloud_host/inspection.rs"),
    ),
    (
        "apps/koru-agent/src/connection.rs",
        include_str!("../../../../../../../apps/koru-agent/src/connection.rs"),
    ),
    (
        "apps/koru-agent/src/delegate_host.rs",
        include_str!("../../../../../../../apps/koru-agent/src/delegate_host.rs"),
    ),
    (
        "apps/koru-agent/src/delegate_report.rs",
        include_str!("../../../../../../../apps/koru-agent/src/delegate_report.rs"),
    ),
    (
        "apps/koru-agent/src/delegate_report/retained.rs",
        include_str!("../../../../../../../apps/koru-agent/src/delegate_report/retained.rs"),
    ),
    (
        "apps/koru-agent/src/delegate_worker.rs",
        include_str!("../../../../../../../apps/koru-agent/src/delegate_worker.rs"),
    ),
    (
        "apps/koru-agent/src/device.rs",
        include_str!("../../../../../../../apps/koru-agent/src/device.rs"),
    ),
    (
        "apps/koru-agent/src/dictation_coordinator.rs",
        include_str!("../../../../../../../apps/koru-agent/src/dictation_coordinator.rs"),
    ),
    (
        "apps/koru-agent/src/enrollment.rs",
        include_str!("../../../../../../../apps/koru-agent/src/enrollment.rs"),
    ),
    (
        "apps/koru-agent/src/event.rs",
        include_str!("../../../../../../../apps/koru-agent/src/event.rs"),
    ),
    (
        "apps/koru-agent/src/gateway_host.rs",
        include_str!("../../../../../../../apps/koru-agent/src/gateway_host.rs"),
    ),
    (
        "apps/koru-agent/src/gateway_worker.rs",
        include_str!("../../../../../../../apps/koru-agent/src/gateway_worker.rs"),
    ),
    (
        "apps/koru-agent/src/global_input/insertion.rs",
        include_str!("../../../../../../../apps/koru-agent/src/global_input/insertion.rs"),
    ),
    (
        "apps/koru-agent/src/global_input/mod.rs",
        include_str!("../../../../../../../apps/koru-agent/src/global_input/mod.rs"),
    ),
    (
        "apps/koru-agent/src/global_input/release.rs",
        include_str!("../../../../../../../apps/koru-agent/src/global_input/release.rs"),
    ),
    (
        "apps/koru-agent/src/global_input/windows.rs",
        include_str!("../../../../../../../apps/koru-agent/src/global_input/windows.rs"),
    ),
    (
        "apps/koru-agent/src/grants.rs",
        include_str!("../../../../../../../apps/koru-agent/src/grants.rs"),
    ),
    (
        "apps/koru-agent/src/grants/identity.rs",
        include_str!("../../../../../../../apps/koru-agent/src/grants/identity.rs"),
    ),
    (
        "apps/koru-agent/src/handshake.rs",
        include_str!("../../../../../../../apps/koru-agent/src/handshake.rs"),
    ),
    (
        "apps/koru-agent/src/hotkey.rs",
        include_str!("../../../../../../../apps/koru-agent/src/hotkey.rs"),
    ),
    (
        "apps/koru-agent/src/identity.rs",
        include_str!("../../../../../../../apps/koru-agent/src/identity.rs"),
    ),
    (
        "apps/koru-agent/src/identity/keychain.rs",
        include_str!("../../../../../../../apps/koru-agent/src/identity/keychain.rs"),
    ),
    (
        "apps/koru-agent/src/identity/profile_lifecycle.rs",
        include_str!("../../../../../../../apps/koru-agent/src/identity/profile_lifecycle.rs"),
    ),
    (
        "apps/koru-agent/src/launched_by.rs",
        include_str!("../../../../../../../apps/koru-agent/src/launched_by.rs"),
    ),
    (
        "apps/koru-agent/src/lib.rs",
        include_str!("../../../../../../../apps/koru-agent/src/lib.rs"),
    ),
    (
        "apps/koru-agent/src/main.rs",
        include_str!("../../../../../../../apps/koru-agent/src/main.rs"),
    ),
    (
        "apps/koru-agent/src/network.rs",
        include_str!("../../../../../../../apps/koru-agent/src/network.rs"),
    ),
    (
        "apps/koru-agent/src/notification_activation.rs",
        include_str!("../../../../../../../apps/koru-agent/src/notification_activation.rs"),
    ),
    (
        "apps/koru-agent/src/paths.rs",
        include_str!("../../../../../../../apps/koru-agent/src/paths.rs"),
    ),
    (
        "apps/koru-agent/src/paths/session.rs",
        include_str!("../../../../../../../apps/koru-agent/src/paths/session.rs"),
    ),
    (
        "apps/koru-agent/src/registry.rs",
        include_str!("../../../../../../../apps/koru-agent/src/registry.rs"),
    ),
    (
        "apps/koru-agent/src/reminders/ledger.rs",
        include_str!("../../../../../../../apps/koru-agent/src/reminders/ledger.rs"),
    ),
    (
        "apps/koru-agent/src/reminders/mod.rs",
        include_str!("../../../../../../../apps/koru-agent/src/reminders/mod.rs"),
    ),
    (
        "apps/koru-agent/src/reminders/model.rs",
        include_str!("../../../../../../../apps/koru-agent/src/reminders/model.rs"),
    ),
    (
        "apps/koru-agent/src/reminders/preferences.rs",
        include_str!("../../../../../../../apps/koru-agent/src/reminders/preferences.rs"),
    ),
    (
        "apps/koru-agent/src/reminders/reconcile.rs",
        include_str!("../../../../../../../apps/koru-agent/src/reminders/reconcile.rs"),
    ),
    (
        "apps/koru-agent/src/reminders/worker.rs",
        include_str!("../../../../../../../apps/koru-agent/src/reminders/worker.rs"),
    ),
    (
        "apps/koru-agent/src/rendezvous.rs",
        include_str!("../../../../../../../apps/koru-agent/src/rendezvous.rs"),
    ),
    (
        "apps/koru-agent/src/route.rs",
        include_str!("../../../../../../../apps/koru-agent/src/route.rs"),
    ),
    (
        "apps/koru-agent/src/routing_log.rs",
        include_str!("../../../../../../../apps/koru-agent/src/routing_log.rs"),
    ),
    (
        "apps/koru-agent/src/run.rs",
        include_str!("../../../../../../../apps/koru-agent/src/run.rs"),
    ),
    (
        "apps/koru-agent/src/service.rs",
        include_str!("../../../../../../../apps/koru-agent/src/service.rs"),
    ),
    (
        "apps/koru-agent/src/session_host.rs",
        include_str!("../../../../../../../apps/koru-agent/src/session_host.rs"),
    ),
    (
        "apps/koru-agent/src/session_worker.rs",
        include_str!("../../../../../../../apps/koru-agent/src/session_worker.rs"),
    ),
    (
        "apps/koru-agent/src/toast_window.rs",
        include_str!("../../../../../../../apps/koru-agent/src/toast_window.rs"),
    ),
    (
        "apps/koru-agent/src/tray.rs",
        include_str!("../../../../../../../apps/koru-agent/src/tray.rs"),
    ),
    (
        "apps/koru-agent/src/update.rs",
        include_str!("../../../../../../../apps/koru-agent/src/update.rs"),
    ),
    (
        "apps/koru-agent/src/voice_window.rs",
        include_str!("../../../../../../../apps/koru-agent/src/voice_window.rs"),
    ),
    (
        "apps/koru-agent/src/windows_identity.rs",
        include_str!("../../../../../../../apps/koru-agent/src/windows_identity.rs"),
    ),
    // Batch 4: the app crates that own only an operating-system surface.
    // `daemon/fake_cloud.rs` is behind the test-support feature, off in
    // every product build, and is left out like a test file.
    (
        "apps/koru-store-server/src/attributes.rs",
        include_str!("../../../../../../../apps/koru-store-server/src/attributes.rs"),
    ),
    (
        "apps/koru-store-server/src/cli.rs",
        include_str!("../../../../../../../apps/koru-store-server/src/cli.rs"),
    ),
    (
        "apps/koru-store-server/src/cloud_inspection.rs",
        include_str!("../../../../../../../apps/koru-store-server/src/cloud_inspection.rs"),
    ),
    (
        "apps/koru-store-server/src/cloud_inspection_host.rs",
        include_str!("../../../../../../../apps/koru-store-server/src/cloud_inspection_host.rs"),
    ),
    (
        "apps/koru-store-server/src/console.rs",
        include_str!("../../../../../../../apps/koru-store-server/src/console.rs"),
    ),
    (
        "apps/koru-store-server/src/daemon.rs",
        include_str!("../../../../../../../apps/koru-store-server/src/daemon.rs"),
    ),
    (
        "apps/koru-store-server/src/daemon/blob_sync.rs",
        include_str!("../../../../../../../apps/koru-store-server/src/daemon/blob_sync.rs"),
    ),
    (
        "apps/koru-store-server/src/daemon/blob_sync/admission.rs",
        include_str!(
            "../../../../../../../apps/koru-store-server/src/daemon/blob_sync/admission.rs"
        ),
    ),
    (
        "apps/koru-store-server/src/daemon/cloud_driver.rs",
        include_str!("../../../../../../../apps/koru-store-server/src/daemon/cloud_driver.rs"),
    ),
    (
        "apps/koru-store-server/src/daemon/cloud_sync.rs",
        include_str!("../../../../../../../apps/koru-store-server/src/daemon/cloud_sync.rs"),
    ),
    (
        "apps/koru-store-server/src/daemon/cloud_sync/comparison.rs",
        include_str!(
            "../../../../../../../apps/koru-store-server/src/daemon/cloud_sync/comparison.rs"
        ),
    ),
    (
        "apps/koru-store-server/src/daemon/cloud_sync/driver.rs",
        include_str!("../../../../../../../apps/koru-store-server/src/daemon/cloud_sync/driver.rs"),
    ),
    (
        "apps/koru-store-server/src/daemon/cloud_sync/live.rs",
        include_str!("../../../../../../../apps/koru-store-server/src/daemon/cloud_sync/live.rs"),
    ),
    (
        "apps/koru-store-server/src/daemon/cloud_sync/rooms.rs",
        include_str!("../../../../../../../apps/koru-store-server/src/daemon/cloud_sync/rooms.rs"),
    ),
    (
        "apps/koru-store-server/src/daemon/dispatch.rs",
        include_str!("../../../../../../../apps/koru-store-server/src/daemon/dispatch.rs"),
    ),
    (
        "apps/koru-store-server/src/daemon/memory.rs",
        include_str!("../../../../../../../apps/koru-store-server/src/daemon/memory.rs"),
    ),
    (
        "apps/koru-store-server/src/daemon/session_io.rs",
        include_str!("../../../../../../../apps/koru-store-server/src/daemon/session_io.rs"),
    ),
    (
        "apps/koru-store-server/src/daemon/store_jobs.rs",
        include_str!("../../../../../../../apps/koru-store-server/src/daemon/store_jobs.rs"),
    ),
    (
        "apps/koru-store-server/src/derived.rs",
        include_str!("../../../../../../../apps/koru-store-server/src/derived.rs"),
    ),
    (
        "apps/koru-store-server/src/events_feed.rs",
        include_str!("../../../../../../../apps/koru-store-server/src/events_feed.rs"),
    ),
    (
        "apps/koru-store-server/src/host.rs",
        include_str!("../../../../../../../apps/koru-store-server/src/host.rs"),
    ),
    (
        "apps/koru-store-server/src/lib.rs",
        include_str!("../../../../../../../apps/koru-store-server/src/lib.rs"),
    ),
    (
        "apps/koru-store-server/src/log.rs",
        include_str!("../../../../../../../apps/koru-store-server/src/log.rs"),
    ),
    (
        "apps/koru-store-server/src/main.rs",
        include_str!("../../../../../../../apps/koru-store-server/src/main.rs"),
    ),
    (
        "apps/koru-store-server/src/projection.rs",
        include_str!("../../../../../../../apps/koru-store-server/src/projection.rs"),
    ),
    (
        "apps/koru-store-server/src/readings.rs",
        include_str!("../../../../../../../apps/koru-store-server/src/readings.rs"),
    ),
    (
        "apps/koru-store-server/src/readings/applier.rs",
        include_str!("../../../../../../../apps/koru-store-server/src/readings/applier.rs"),
    ),
    (
        "apps/koru-store-server/src/readings/coordinator.rs",
        include_str!("../../../../../../../apps/koru-store-server/src/readings/coordinator.rs"),
    ),
    (
        "apps/koru-store-server/src/readings/corrections.rs",
        include_str!("../../../../../../../apps/koru-store-server/src/readings/corrections.rs"),
    ),
    (
        "apps/koru-store-server/src/readings/feed.rs",
        include_str!("../../../../../../../apps/koru-store-server/src/readings/feed.rs"),
    ),
    (
        "apps/koru-store-server/src/readings/hub.rs",
        include_str!("../../../../../../../apps/koru-store-server/src/readings/hub.rs"),
    ),
    (
        "apps/koru-store-server/src/readings/installer.rs",
        include_str!("../../../../../../../apps/koru-store-server/src/readings/installer.rs"),
    ),
    (
        "apps/koru-store-server/src/readings/items.rs",
        include_str!("../../../../../../../apps/koru-store-server/src/readings/items.rs"),
    ),
    (
        "apps/koru-store-server/src/readings/launcher.rs",
        include_str!("../../../../../../../apps/koru-store-server/src/readings/launcher.rs"),
    ),
    (
        "apps/koru-store-server/src/readings/mirror.rs",
        include_str!("../../../../../../../apps/koru-store-server/src/readings/mirror.rs"),
    ),
    (
        "apps/koru-store-server/src/readings/power.rs",
        include_str!("../../../../../../../apps/koru-store-server/src/readings/power.rs"),
    ),
    (
        "apps/koru-store-server/src/readings/supervised.rs",
        include_str!("../../../../../../../apps/koru-store-server/src/readings/supervised.rs"),
    ),
    (
        "apps/koru-store-server/src/replication.rs",
        include_str!("../../../../../../../apps/koru-store-server/src/replication.rs"),
    ),
    (
        "apps/koru-store-server/src/root_inspection.rs",
        include_str!("../../../../../../../apps/koru-store-server/src/root_inspection.rs"),
    ),
    (
        "apps/koru-store-server/src/search.rs",
        include_str!("../../../../../../../apps/koru-store-server/src/search.rs"),
    ),
    (
        "apps/koru-store-server/src/store_backup.rs",
        include_str!("../../../../../../../apps/koru-store-server/src/store_backup.rs"),
    ),
    (
        "apps/koru-store-server/src/sync_control.rs",
        include_str!("../../../../../../../apps/koru-store-server/src/sync_control.rs"),
    ),
    (
        "apps/koru-store-server/src/systemdoc.rs",
        include_str!("../../../../../../../apps/koru-store-server/src/systemdoc.rs"),
    ),
    (
        "apps/koru-store-server/src/tagnames.rs",
        include_str!("../../../../../../../apps/koru-store-server/src/tagnames.rs"),
    ),
    (
        "apps/koru-store-server/src/tasks.rs",
        include_str!("../../../../../../../apps/koru-store-server/src/tasks.rs"),
    ),
    (
        "apps/koru-store-server/src/tray.rs",
        include_str!("../../../../../../../apps/koru-store-server/src/tray.rs"),
    ),
    (
        "apps/koru-notification-owner/src/main.rs",
        include_str!("../../../../../../../apps/koru-notification-owner/src/main.rs"),
    ),
];

/// The app crates, as Rust code names them, and where their source is.
const CRATES: &[(&str, &str)] = &[
    ("koru", "apps/koru/src/"),
    ("koru_document", "apps/koru-document/src/"),
    ("koru_agent", "apps/koru-agent/src/"),
    ("koru_store_server", "apps/koru-store-server/src/"),
    (
        "koru_notification_owner",
        "apps/koru-notification-owner/src/",
    ),
];

/// Whether a record's owner is one of the app crates.
pub(super) fn owns(owner: &str) -> bool {
    CRATES
        .iter()
        .any(|(krate, _)| krate.replace('_', "-") == owner)
}

/// Whether a file is an app crate's, which says how its declarations read.
pub(super) fn is_app_file(file: &str) -> bool {
    CRATES.iter().any(|(_, root)| file.starts_with(root))
}

fn app_source(path: &str) -> Option<&'static str> {
    SOURCES
        .iter()
        .find(|(file, _)| *file == path)
        .map(|(_, text)| *text)
}

/// The files a symbol's module covers, and the item path left after it:
/// `koru::mini_app::chrome::Chrome::open_selector` is `mini_app/chrome.rs`
/// (and any children) with `Chrome::open_selector` left over. The longest
/// module prefix that is a compiled-in file wins; the crate root is its
/// `main.rs` or `lib.rs` alone.
fn module_of(symbol: &str) -> Option<(Vec<&'static str>, Vec<&str>)> {
    let segments: Vec<&str> = symbol.split("::").collect();
    let root = CRATES
        .iter()
        .find(|(krate, _)| *krate == segments[0])
        .map(|(_, root)| *root)?;
    for split in (2..segments.len()).rev() {
        let path = segments[1..split].join("/");
        let own = [format!("{root}{path}.rs"), format!("{root}{path}/mod.rs")];
        if own.iter().any(|file| app_source(file).is_some()) {
            let children = format!("{root}{path}/");
            let files = SOURCES
                .iter()
                .filter(|(file, _)| own.contains(&file.to_string()) || file.starts_with(&children))
                .map(|(_, text)| *text)
                .collect();
            return Some((files, segments[split..].to_vec()));
        }
    }
    let files: Vec<&'static str> = ["main.rs", "lib.rs"]
        .iter()
        .filter_map(|file| app_source(&format!("{root}{file}")))
        .collect();
    (!files.is_empty()).then(|| (files, segments[1..].to_vec()))
}

/// Whether `text` declares `item`, whatever its visibility.
fn declares_any(text: &str, item: &str) -> bool {
    let ident = |c: char| c.is_ascii_alphanumeric() || c == '_';
    [
        format!("struct {item}"),
        format!("enum {item}"),
        format!("trait {item}"),
        format!("type {item}"),
        format!("mod {item}"),
        format!("fn {item}("),
        format!("fn {item}<"),
        format!("const {item}:"),
        format!("static {item}:"),
    ]
    .iter()
    .any(|pattern| {
        text.match_indices(pattern.as_str()).any(|(at, _)| {
            let before = text[..at].chars().next_back().is_none_or(|c| !ident(c));
            let after = pattern.ends_with(['(', '<', ':'])
                || text[at + pattern.len()..]
                    .chars()
                    .next()
                    .is_none_or(|c| !ident(c));
            before && after
        })
    }) || text.lines().map(str::trim_start).any(|line| {
        (line.starts_with("pub use ") || line.starts_with("pub(crate) use "))
            && line.split(|c: char| !ident(c)).any(|word| word == item)
    })
}

/// Every app symbol a record names is declared where its path says: the
/// item in its module's files, and for `Type::method` both the type and the
/// method.
pub(super) fn declared(symbol: &str) -> bool {
    let Some((files, item)) = module_of(symbol) else {
        return false;
    };
    let found = |name: &str| files.iter().any(|text| declares_any(text, name));
    match item.as_slice() {
        [item] => found(item),
        [parent, item] if parent.starts_with(|c: char| c.is_ascii_uppercase()) => {
            found(parent) && found(item)
        }
        _ => false,
    }
}

/// The members of `enum <name>` in `source`, whatever its visibility, read
/// the way the crates' option checks read a `pub enum`.
pub(super) fn enum_members(source: &'static str, name: &str) -> Vec<&'static str> {
    let opening = [format!("enum {name} {{"), format!("enum {name}<")]
        .iter()
        .find_map(|pattern| source.find(pattern.as_str()))
        .unwrap_or_else(|| panic!("the source no longer declares `enum {name}`"));
    let body = &source[opening..];
    let body = &body[body.find('{').expect("the enum opens") + 1..];
    let body = &body[..body.find("\n}").expect("the enum closes")];
    body.lines()
        .filter(|line| line.starts_with("    ") && !line.starts_with("     "))
        .map(str::trim)
        .filter(|line| !line.starts_with("//") && !line.starts_with('#'))
        .filter_map(|line| {
            let end = line
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .unwrap_or(line.len());
            let ident = &line[..end];
            (!ident.is_empty() && ident.starts_with(|c: char| c.is_ascii_uppercase()))
                .then_some(ident)
        })
        .collect()
}

/// Whether `source` declares a constant or a function of this name, whatever
/// its visibility.
pub(super) fn declares_value(source: &str, ident: &str, declared: Declared) -> bool {
    match declared {
        Declared::Consts => source.contains(&format!("const {ident}:")),
        _ => source.contains(&format!("fn {ident}(")),
    }
}

/// The modules an app file declares, whatever their visibility, in order,
/// leaving out the test modules named as such. An inline `mod x { … }` is
/// not a file and is not read.
fn declared_modules(text: &'static str) -> Vec<&'static str> {
    code(text)
        .filter_map(|line| {
            let rest = ["pub(crate) mod ", "pub(super) mod ", "pub mod ", "mod "]
                .iter()
                .find_map(|prefix| line.strip_prefix(prefix))?;
            let name = rest.strip_suffix(';')?;
            (!name.ends_with("tests")).then_some(name)
        })
        .collect()
}

/// One app file that declares modules: the records whose items it declares
/// itself, and how each module it declares is accounted for.
pub(super) struct Root {
    pub(super) owner: &'static str,
    pub(super) file: &'static str,
    pub(super) own: &'static [&'static str],
    pub(super) modules: &'static [(&'static str, Module)],
}

/// The baselines, an app file at a time.
pub(super) const ROOTS: &[Root] = &[
    Root {
        owner: "koru",
        file: "apps/koru/src/main.rs",
        own: &["H-APP-HOST"],
        modules: &[
            (
                "agent",
                Module::Excluded(
                    "io: the window's link to the Agent process (AgentLink, update and CLI feeds)",
                ),
            ),
            (
                "agent_accounts",
                Module::Excluded(
                    "data: the window's agent accounts, their operations and plan usage; draws nothing",
                ),
            ),
            (
                "agent_sign_in",
                Module::Excluded(
                    "io: shared local coding-agent CLI sign-in orchestrator across surfaces; draws nothing",
                ),
            ),
            ("ai_chat_view", Module::Records(&["H-APP-TAB-HOSTS"])),
            (
                "app_menu",
                Module::Excluded("io: the Linux desktop entry's worker; draws nothing"),
            ),
            // The Bot tab hosts the managed conversation and the assignment
            // origin bar. Roster and context panes still await dedicated records.
            ("bots", Module::Records(&["H-APP-TAB-HOSTS"])),
            (
                "bots_hub",
                Module::Excluded(
                    "orchestration: one process reader for Bot summaries and marks, draws nothing",
                ),
            ),
            ("bubble", Module::Records(&["H-APP-TAB-HOSTS"])),
            (
                "build_stamp",
                Module::Excluded("data: the build's branch, which the caption's branch chip draws"),
            ),
            ("canvas_view", Module::Records(&["C-CANVAS-TAB"])),
            (
                "chat_diagrams",
                Module::Excluded(
                    "orchestration: hands the chat's diagram requests to the diagram worker",
                ),
            ),
            (
                "cloud_desktop",
                Module::Excluded("Windows preview host for the existing C-WEB-SURFACE boundary"),
            ),
            // Koru Projects hosts the Code Home tab, worktree headers, files pane,
            // and project/worktree dialogs. Dedicated UI Lab records await follow-up.
            ("code", Module::Records(&["H-APP-TAB-HOSTS"])),
            (
                "console",
                Module::Excluded("support: attaches a console on Windows; a no-op elsewhere"),
            ),
            ("diff", Module::Records(&["C-VERSION-COMPARE"])),
            ("dock_button", Module::Records(&["C-DOCK-BUTTON"])),
            ("feedback", Module::Records(&["C-FEEDBACK-PAGE"])),
            (
                "format",
                Module::Excluded("support: the display language and date and size wording"),
            ),
            (
                "global_dictation",
                Module::Excluded("data: what the Agent last said about dictation into other apps"),
            ),
            (
                "input_engine",
                Module::Excluded("support: a thread-local text engine for input-time layout"),
            ),
            ("leaf", Module::Records(&["H-APP-LEAF"])),
            ("library_page", Module::Records(&["C-LIBRARY-PAGE"])),
            ("mainview", Module::Records(&["H-MAIN-VIEW"])),
            ("manage", Module::Records(&["C-MANAGE"])),
            (
                "manager_view",
                Module::Records(&["H-MANAGER-VIEW", "C-POPOUT-CLOSE-DIALOG"]),
            ),
            ("mini_app", Module::Records(&["C-MINI-APP"])),
            (
                "new_tab",
                Module::Excluded(
                    "host: gives KoruSearchSurface a tab's size and place; the surface draws itself",
                ),
            ),
            ("notepad_view", Module::Records(&["H-APP-TAB-HOSTS"])),
            ("ocr_view", Module::Records(&["C-OCR-TAB"])),
            ("panes", Module::Records(&["C-EXPLORE"])),
            (
                "reminder_settings",
                Module::Excluded(
                    "data: the reminder preferences state and controller C-REMINDER-SETTINGS draws",
                ),
            ),
            (
                "reopen_claim",
                Module::Excluded("io: the update reopen claim under the channel root"),
            ),
            ("result_document", Module::Records(&["H-APP-TAB-HOSTS"])),
            ("result_view", Module::Records(&["H-APP-TAB-HOSTS"])),
            ("run_view", Module::Records(&["H-APP-TAB-HOSTS"])),
            (
                "schedule_index",
                Module::Excluded(
                    "data: the scheduled delegations' index the Agents navigator reads",
                ),
            ),
            (
                "schedule_words",
                Module::Excluded("data: how a schedule is worded"),
            ),
            ("search", Module::Records(&["H-APP-TAB-HOSTS"])),
            ("session_offer", Module::Records(&["C-SESSION-OFFER"])),
            ("session_tab", Module::Records(&["H-APP-TAB-HOSTS"])),
            ("settings_view", Module::Records(&["H-APP-TAB-HOSTS"])),
            ("socials_view", Module::Records(&["H-APP-TAB-HOSTS"])),
            (
                "support",
                Module::Records(&["C-SUPPORT-VIEW", "C-SUPPORT-FAB"]),
            ),
            ("task_pane", Module::Records(&["C-TASK-WINDOW"])),
            ("taskbar", Module::Records(&["C-JUMP-LIST"])),
            (
                "tasks",
                Module::Excluded("orchestration: task command attempts and carets"),
            ),
            ("tasks_view", Module::Records(&["C-TASKS-VIEW"])),
            (
                "terminal_prefs",
                Module::Excluded("data: process-wide terminal settings and looks"),
            ),
            ("trash", Module::Records(&["C-TRASH-PAGE"])),
            (
                "ui_lab",
                Module::Excluded("the UI Lab itself, which this registry belongs to"),
            ),
            (
                "website",
                Module::Excluded("data: the product website's URLs"),
            ),
            ("welcome", Module::Records(&["C-APP-WELCOME"])),
            (
                "whatsnew",
                Module::Excluded(
                    "data: release notes and the update greeting, shown through a read-only Leaf",
                ),
            ),
            (
                "perf",
                Module::Excluded("test-only: #[cfg(test)] keystroke-cost baselines"),
            ),
        ],
    },
    Root {
        owner: "koru-document",
        file: "apps/koru-document/src/lib.rs",
        own: &["C-DOCUMENT-WINDOW"],
        modules: &[
            ("blockmenu", Module::Records(&["C-DOCUMENT-MENUS"])),
            ("bubble", Module::Records(&["C-FORMAT-BUBBLE"])),
            ("caption", Module::Records(&["C-DOCUMENT-WINDOW"])),
            ("context_menu", Module::Records(&["C-DOCUMENT-MENUS"])),
            (
                "diagrams",
                Module::Excluded("io: the line to the diagram worker"),
            ),
            (
                "docview",
                Module::Excluded(
                    "data: the command vocabulary and caret state the bubble and menus show",
                ),
            ),
            ("draw", Module::Records(&["C-DOCUMENT-WINDOW"])),
            ("menu", Module::Records(&["C-DOCUMENT-MENUS"])),
            ("page_menu", Module::Records(&["C-DOCUMENT-MENUS"])),
            ("search", Module::Records(&["C-FIND-REPLACE"])),
            (
                "spelling",
                Module::Excluded("support: the spell-check controller; the editor draws its marks"),
            ),
            (
                "structure",
                Module::Excluded("support: indent and outdent rules"),
            ),
            ("view", Module::Records(&["C-DOCUMENT-WINDOW"])),
            ("window_menu", Module::Records(&["C-DOCUMENT-MENUS"])),
        ],
    },
    Root {
        owner: "koru-agent",
        file: "apps/koru-agent/src/lib.rs",
        own: &[],
        modules: &[
            ("account", Module::Excluded("io: account sync and delivery")),
            ("app", Module::Records(&["C-AGENT-SEARCH-WINDOW"])),
            (
                "bots_host",
                Module::Excluded(
                    "io: the Agent's supervision of the native Bots engine worker; draws nothing",
                ),
            ),
            (
                "bots_worker",
                Module::Excluded("io: the Bots engine and Bot worker process roles; draws nothing"),
            ),
            ("build_stamp", Module::Excluded("data: the build record")),
            (
                "capture_spool",
                Module::Excluded("io: what was captured and is not delivered yet, on the disk"),
            ),
            (
                "chat_prompts",
                Module::Excluded("orchestration: which chats have their first words"),
            ),
            ("cli", Module::Excluded("orchestration: the command line")),
            (
                "cli_updates",
                Module::Excluded("io: coding-agent CLI updates"),
            ),
            ("client", Module::Excluded("io: the client connection")),
            (
                "clip_record",
                Module::Excluded("io: the workspace last in front, on the disk for web clips"),
            ),
            ("cloud_host", Module::Excluded("io: the Cloud host")),
            (
                "cloud_reconcile",
                Module::Excluded(
                    "orchestration: when the Agent re-applies the remembered Cloud sync choices, on the Store's catalog watch; no window",
                ),
            ),
            (
                "connection",
                Module::Excluded("io: one window's connection"),
            ),
            ("delegate_host", Module::Excluded("io: delegated work")),
            (
                "delegate_report",
                Module::Excluded("data: delegated work reports"),
            ),
            (
                "delegate_worker",
                Module::Excluded("io: the delegation worker"),
            ),
            ("device", Module::Excluded("data: this device")),
            (
                "dictation_coordinator",
                Module::Excluded("orchestration: the dictation phases the voice windows show"),
            ),
            ("enrollment", Module::Excluded("io: device enrollment")),
            (
                "event",
                Module::Excluded("data: events and the tray's asks"),
            ),
            ("gateway_host", Module::Excluded("io: the API gateway host")),
            ("gateway_worker", Module::Excluded("io: the gateway worker")),
            (
                "global_input",
                Module::Excluded("io: held keys and text insertion"),
            ),
            ("grants", Module::Excluded("data: access grants")),
            ("handshake", Module::Excluded("io: the window handshake")),
            (
                "hotkey",
                Module::Excluded("io: global shortcut registration"),
            ),
            (
                "identity",
                Module::Excluded("io: device identity and keychain"),
            ),
            (
                "launched_by",
                Module::Excluded("support: who launched the Agent"),
            ),
            ("mcp_host", Module::Excluded("io: the supervised MCP host")),
            (
                "mcp_worker",
                Module::Excluded("io: the supervised MCP relay worker"),
            ),
            ("network", Module::Excluded("io: networking")),
            (
                "notification_activation",
                Module::Excluded("io: the Windows toast activation callback"),
            ),
            ("paths", Module::Excluded("data: the Agent's paths")),
            (
                "registry",
                Module::Excluded("data: the connection registry"),
            ),
            (
                "reminders",
                Module::Excluded("orchestration: reminder scheduling and the system toasts"),
            ),
            ("rendezvous", Module::Excluded("io: rendezvous")),
            ("route", Module::Excluded("orchestration: routing")),
            ("routing_log", Module::Excluded("io: the routing log")),
            (
                "run",
                Module::Excluded("orchestration: the Agent's window loop host and startup"),
            ),
            (
                "server",
                Module::Excluded(
                    "io: the display-free supervisor (koru-agent --server); draws nothing",
                ),
            ),
            (
                "service",
                Module::Excluded("io: services, with the Store backup's system dialogs"),
            ),
            ("session_host", Module::Excluded("io: the session host")),
            ("session_worker", Module::Excluded("io: the session worker")),
            (
                "task_capture",
                Module::Excluded("io: captured tasks, delivered to the Store"),
            ),
            ("toast_window", Module::Records(&["C-AGENT-TOAST-WINDOW"])),
            ("tray", Module::Records(&["C-AGENT-TRAY"])),
            (
                "update",
                Module::Excluded("io: updates, with their system dialogs"),
            ),
            ("voice_window", Module::Records(&["C-AGENT-VOICE-WINDOW"])),
            (
                "windows_identity",
                Module::Excluded("io: sparse-package registration"),
            ),
        ],
    },
    Root {
        owner: "koru",
        file: "apps/koru/src/notepad_view.rs",
        own: &["H-APP-TAB-HOSTS"],
        modules: &[
            ("accessibility", Module::Records(&["H-APP-TAB-HOSTS"])),
            ("formatted", Module::Records(&["H-APP-TAB-HOSTS"])),
            ("preview", Module::Records(&["H-APP-TAB-HOSTS"])),
            ("rename", Module::Records(&["H-APP-TAB-HOSTS"])),
            (
                "state",
                Module::Excluded("data: retained file editor and save state"),
            ),
            ("status", Module::Records(&["H-APP-TAB-HOSTS"])),
            (
                "text_access",
                Module::Excluded(
                    "data: converts selections between editor and accessibility coordinates",
                ),
            ),
        ],
    },
    Root {
        owner: "koru",
        file: "apps/koru/src/panes/directory_tree.rs",
        own: &["C-EXPLORE"],
        modules: &[],
    },
    Root {
        owner: "koru",
        file: "apps/koru/src/mainview/directory_file_close.rs",
        own: &["H-MAIN-VIEW"],
        modules: &[
            (
                "state",
                Module::Excluded("data: the save, discard and cancel sequence for file close"),
            ),
            ("accessibility", Module::Records(&["H-MAIN-VIEW"])),
        ],
    },
    Root {
        owner: "koru",
        file: "apps/koru/src/mainview/directory_files.rs",
        own: &["H-APP-TAB-HOSTS"],
        modules: &[(
            "ime",
            Module::Excluded("orchestration: routes native composition to the active file pane"),
        )],
    },
    Root {
        owner: "koru",
        file: "apps/koru/src/mainview/directory_mutations.rs",
        own: &["H-MAIN-VIEW"],
        modules: &[("accessibility", Module::Records(&["H-MAIN-VIEW"]))],
    },
    Root {
        owner: "koru",
        file: "apps/koru/src/mainview/directory_removal.rs",
        own: &[],
        modules: &[(
            "receipt",
            Module::Excluded(
                "data: validates post-detachment receipts before retiring visible occurrences",
            ),
        )],
    },
    Root {
        owner: "koru",
        file: "apps/koru/src/mainview/directory_roots.rs",
        own: &["C-EXPLORE-POPOVERS"],
        modules: &[
            ("accessibility", Module::Records(&["C-EXPLORE-POPOVERS"])),
            (
                "generation",
                Module::Excluded(
                    "data: compares directory query generations before adopting worker replies",
                ),
            ),
            (
                "pages",
                Module::Excluded(
                    "orchestration: feeds an external folder's C-LIBRARY-PAGE from its listing and answers its cards' requests; paints nothing",
                ),
            ),
        ],
    },
    Root {
        owner: "koru",
        file: "apps/koru/src/panes/mod.rs",
        own: &[],
        modules: &[
            ("context", Module::Records(&["C-CONTEXT-COLUMN"])),
            ("directory_tree", Module::Records(&["C-EXPLORE"])),
            ("explore", Module::Records(&["C-EXPLORE"])),
            (
                "fold",
                Module::Excluded(
                    "dead code: every painting item is #[allow(dead_code)], unconstructed since the ADR-262 move",
                ),
            ),
            ("home", Module::Records(&["C-HOME-PAGE"])),
            ("sidebar", Module::Records(&["C-APPS-RAIL"])),
        ],
    },
    Root {
        owner: "koru",
        file: "apps/koru/src/panes/explore.rs",
        own: &["C-EXPLORE"],
        modules: &[
            ("accessibility", Module::Records(&["C-EXPLORE"])),
            ("actions", Module::Records(&["C-EXPLORE"])),
            (
                "apps_rail_drag",
                Module::Excluded("orchestration: dragging a rail square to reorder it"),
            ),
            ("apps_rail_elements", Module::Records(&["C-APPS-RAIL"])),
            (
                "canvases",
                Module::Excluded("data: the canvas rows the explore list paints"),
            ),
            ("heading_elements", Module::Records(&["C-EXPLORE"])),
            ("home_nav", Module::Records(&["C-HOME-NAV"])),
            (
                "organization_sync",
                Module::Excluded("data: the sync state behind the visible sync word"),
            ),
            ("quick_filter", Module::Records(&["C-EXPLORE"])),
            ("rail", Module::Records(&["C-TASKS-RAIL"])),
            (
                "rail_overflow",
                Module::Excluded("data: which rail items fit and which go to More views"),
            ),
            (
                "slides",
                Module::Excluded("support: the rows' vertical slide offsets; draws nothing"),
            ),
            (
                "workspace_menu_elements",
                Module::Records(&["C-EXPLORE-POPOVERS"]),
            ),
            ("help", Module::Records(&["C-EXPLORE-POPOVERS"])),
            (
                "popover_baseline",
                Module::Excluded("test-only: #[cfg(test)] baseline of the popovers' geometry"),
            ),
            ("popover_elements", Module::Records(&["C-EXPLORE-POPOVERS"])),
        ],
    },
    Root {
        owner: "koru",
        file: "apps/koru/src/panes/explore/help.rs",
        own: &["C-EXPLORE-POPOVERS"],
        modules: &[(
            "flyout",
            Module::Excluded(
                "support: retained Profile-menu state and Help submenu geometry; paints through existing pages",
            ),
        )],
    },
    Root {
        owner: "koru",
        file: "apps/koru/src/panes/sidebar/mod.rs",
        own: &[],
        modules: &[
            ("apps_rail", Module::Records(&["C-APPS-RAIL"])),
            ("rail_elements", Module::Records(&["C-APPS-RAIL"])),
            ("rail_order", Module::Records(&["C-APPS-RAIL"])),
        ],
    },
    Root {
        owner: "koru",
        file: "apps/koru/src/mainview/mod.rs",
        own: &["H-MAIN-VIEW"],
        modules: &[
            (
                "harness",
                Module::Excluded("test-only: #[cfg(test)] fixtures for the container's suite"),
            ),
            ("accessibility", Module::Records(&["H-MAIN-VIEW"])),
            (
                "agent_account_ops",
                Module::Excluded(
                    "orchestration: the Settings accounts cards, the chats' account rows and the sign-in tab; draws nothing",
                ),
            ),
            ("agent_cli_updates", Module::Records(&["C-AGENT-CLI-CARDS"])),
            (
                "agent_install",
                Module::Excluded(
                    "orchestration: installs a coding agent's command-line tool; draws nothing",
                ),
            ),
            (
                "agent_mcp",
                Module::Excluded(
                    "orchestration: registers the MCP bridge with a coding agent; draws nothing",
                ),
            ),
            (
                "agent_providers",
                Module::Excluded(
                    "data: the coding-agent provider catalog the container offers; draws nothing",
                ),
            ),
            (
                "assign_observer",
                Module::Excluded(
                    "orchestration: observes durable document changes and refreshes visible assignment summaries on the worker",
                ),
            ),
            (
                "assignment",
                Module::Records(&["C-DELEGATE-FORM", "H-APP-TAB-HOSTS"]),
            ),
            (
                "assignment_pills",
                Module::Excluded(
                    "data: maps thread summaries to localized captions and routes activation. P-PILL paints the result in Documents and Tasks",
                ),
            ),
            (
                "bot_context",
                Module::Excluded(
                    "Bots branch: a Bot tab's context pane (Library and Routines) beside the conversation; UI Lab record pending",
                ),
            ),
            (
                "bot_diagnostics",
                Module::Excluded(
                    "io: exports content-free Bot activity through the native save dialog and reports completion through the shared toast",
                ),
            ),
            (
                "bot_lifecycle",
                Module::Excluded(
                    "Bots branch: archive, trash and restore of a Bot from the window; UI Lab record pending",
                ),
            ),
            (
                "bot_metrics",
                Module::Excluded(
                    "Opens the Metrics tab and routes verified conversations. The view is drawn in bots/metrics.",
                ),
            ),
            (
                "bot_onboard",
                Module::Excluded(
                    "Bots branch: the empty roster's first-Bot view; UI Lab record pending",
                ),
            ),
            (
                "bot_queue",
                Module::Excluded(
                    "orchestration: opens the waiting tab and binds its main-chat pill to BotsHub",
                ),
            ),
            (
                "bot_roster",
                Module::Excluded(
                    "orchestration: the window's Bots roster reads, refreshes and its link to the explorer; draws nothing of its own",
                ),
            ),
            (
                "bot_work",
                Module::Excluded(
                    "orchestration: hosting a Bot reply's work reader over the window; draws nothing of its own",
                ),
            ),
            (
                "bots",
                Module::Excluded(
                    "orchestration: opening, labelling and routing Bot tabs in the pane tree; draws nothing of its own",
                ),
            ),
            (
                "canvas",
                Module::Excluded(
                    "orchestration: the canvas tab's wiring to its document; draws nothing",
                ),
            ),
            (
                "canvas_chain",
                Module::Excluded(
                    "orchestration: runs a canvas workflow chain for the canvas tab; draws nothing",
                ),
            ),
            (
                "canvas_runs",
                Module::Excluded("orchestration: the canvas tab's agent runs; draws nothing"),
            ),
            (
                "chat_requests",
                Module::Excluded(
                    "orchestration: hands chat requests to their host and draws nothing",
                ),
            ),
            (
                "chat_status",
                Module::Excluded(
                    "data: the chats' status book behind the tab strip's status marks",
                ),
            ),
            ("chats_window", Module::Records(&["H-APP-TAB-HOSTS"])),
            (
                "cloud_pods",
                Module::Excluded(
                    "orchestration: syncs Cloud Pod inventory, overlap checks, and dashboard/tab navigation; draws nothing of its own",
                ),
            ),
            (
                "chrome_debug",
                Module::Excluded("io: chrome diagnostics to stderr"),
            ),
            ("chrome_focus", Module::Records(&["C-LANE"])),
            (
                "closed_tabs",
                Module::Excluded("data: the reopen list of closed tabs"),
            ),
            (
                "cloud_setup",
                Module::Excluded(
                    "orchestration: checks the selected Bot and opens the operator helper using the existing menu and toast",
                ),
            ),
            (
                "cloud_sync",
                Module::Excluded("data: the Cloud sync panel's state, drawn by the context column"),
            ),
            (
                "code",
                Module::Excluded(
                    "orchestration: opening, labelling and routing Code projects, worktrees and tabs in the pane tree; draws nothing of its own",
                ),
            ),
            ("context_menu", Module::Records(&["C-APP-MENUS"])),
            ("delegate", Module::Records(&["C-DELEGATE-FORM"])),
            ("dictation", Module::Records(&["C-DICTATION-STRIP"])),
            ("directory_file_close", Module::Records(&["H-MAIN-VIEW"])),
            ("directory_files", Module::Records(&["H-APP-TAB-HOSTS"])),
            (
                "directory_mutations",
                Module::Excluded(
                    "orchestration: requests native entry mutations and invokes the shared inline rename field",
                ),
            ),
            (
                "directory_removal",
                Module::Excluded(
                    "orchestration: applies directory detachment receipts to the current view",
                ),
            ),
            (
                "directory_roots",
                Module::Records(&["C-EXPLORE-POPOVERS", "H-MAIN-VIEW"]),
            ),
            ("dock", Module::Records(&["C-DOCK-BUTTON"])),
            (
                "document_appearance",
                Module::Excluded(
                    "orchestration: applies a document's page appearance; draws nothing",
                ),
            ),
            (
                "document_previews",
                Module::Excluded(
                    "orchestration: reads and draws the previews of pages Bots made for the chats' tiles; draws nothing of its own",
                ),
            ),
            (
                "draw",
                Module::Records(&[
                    "H-MAIN-VIEW",
                    "C-LANE",
                    "C-APP-CAPTION",
                    "C-APP-ZOOM-FLASH",
                    "C-APP-MENUS",
                ]),
            ),
            ("error_dialog", Module::Records(&["C-ERROR-DIALOG"])),
            (
                "file_images",
                Module::Excluded(
                    "orchestration: holds the shared KoruMediaViewer open over a workspace picture and carries out its actions; the viewer is C-MEDIA-VIEWER's and draws itself",
                ),
            ),
            (
                "file_paste",
                Module::Excluded(
                    "orchestration: asks where pasted files go through the shared koru_ui::Choice dialog and hands the answer to the import; builds the dialog's words, paints nothing",
                ),
            ),
            ("file_preview", Module::Records(&["C-CHAT-FILE-PREVIEW"])),
            (
                "files_reader",
                Module::Excluded(
                    "io: reads the reader's state off the UI thread once per Files-menu opening, for C-APP-MENUS's entries",
                ),
            ),
            ("font_picker", Module::Records(&["C-FONT-PICKER"])),
            (
                "help_menu",
                Module::Excluded(
                    "data: the help menu's rows; its popover is panes/explore/help.rs",
                ),
            ),
            (
                "history",
                Module::Excluded(
                    "data: the document history panel's state, drawn by the context column",
                ),
            ),
            ("icon_action", Module::Records(&["C-APP-CAPTION"])),
            ("import_dialog", Module::Records(&["C-IMPORT-DIALOG"])),
            (
                "keys",
                Module::Excluded(
                    "orchestration: the chords the container claims before a view sees them",
                ),
            ),
            (
                "launcher",
                Module::Excluded(
                    "orchestration: feeds KoruSearchSurface its facts on a New Tab and the Ctrl+K panel, and opens what is chosen there; the surface draws itself",
                ),
            ),
            ("layout", Module::Records(&["H-MAIN-VIEW"])),
            (
                "library",
                Module::Excluded(
                    "orchestration: the folder page's wiring to the listing; draws nothing",
                ),
            ),
            ("link_device", Module::Records(&["C-LINK-DEVICE-PANEL"])),
            (
                "linked_devices",
                Module::Excluded("data: the linked-devices list the Manage tab draws"),
            ),
            (
                "mini_app",
                Module::Excluded(
                    "orchestration: opens, lands and refines mini-app tabs; the mini app draws itself",
                ),
            ),
            (
                "mini_app_artifacts",
                Module::Excluded("orchestration: drains the mini app's save and open answers"),
            ),
            ("mini_app_pins", Module::Records(&["C-APP-MENUS"])),
            ("move_to", Module::Records(&["C-MOVE-TO"])),
            (
                "nav",
                Module::Excluded(
                    "orchestration: where the window is standing and how it gets back",
                ),
            ),
            (
                "nav_debug",
                Module::Excluded("io: navigation diagnostics to stderr"),
            ),
            (
                "new_bot",
                Module::Excluded("Bots branch: the New bot dialog; UI Lab record pending"),
            ),
            ("new_document", Module::Records(&["C-NAME-PROMPTS"])),
            ("new_list", Module::Records(&["C-NAME-PROMPTS"])),
            (
                "object_links",
                Module::Excluded(
                    "orchestration: starts a chat from a paragraph, tells the pages on screen what their chat links are called, and opens one or says why not. P-PILL paints the object in Documents",
                ),
            ),
            (
                "open",
                Module::Excluded(
                    "orchestration: how a document arrives in a tab; the drop preview it computes is painted by draw",
                ),
            ),
            (
                "opened",
                Module::Excluded("state: what was opened here, told to Recent; it draws nothing"),
            ),
            (
                "panes",
                Module::Records(&["C-PANE-SPLITS", "C-APP-CAPTION"]),
            ),
            ("place_chooser", Module::Records(&["C-APP-MENUS"])),
            (
                "profile_probe",
                Module::Excluded("io: probes whether a Profile is reachable"),
            ),
            ("profile_wait", Module::Records(&["C-PROFILE-WAIT"])),
            ("quick_switch", Module::Records(&["C-QUICK-SWITCH"])),
            ("rail_overflow", Module::Records(&["C-APP-MENUS"])),
            (
                "reader_offer",
                Module::Excluded(
                    "orchestration: puts the reader's offer line on the import summary's toast and carries out Turn on and Not now; the toast is the shared KoruToast and the line's words are koru-search-ui's",
                ),
            ),
            ("recording", Module::Records(&["C-RECORDING-SETUP"])),
            ("reminder_creation", Module::Records(&["C-REMINDER-EDITOR"])),
            (
                "reminder_management",
                Module::Records(&["C-REMINDER-EDITOR"]),
            ),
            ("reminder_shell", Module::Records(&["C-REMINDER-EDITOR"])),
            (
                "reminders",
                Module::Excluded(
                    "orchestration: drains the editor's reminder requests (H-EDITOR-REMINDERS) and the Agent's reminder state into the reminder surfaces",
                ),
            ),
            ("reminders_view", Module::Records(&["C-REMINDER-EDITOR"])),
            (
                "routine_startup",
                Module::Excluded(
                    "Bots branch: the one-time start-at-login offer when a first Routine is on; UI Lab record pending",
                ),
            ),
            (
                "routing",
                Module::Excluded("orchestration: which surface an input goes to"),
            ),
            (
                "run_trash",
                Module::Excluded(
                    "orchestration: the confirm and toast content for trashed runs, drawn by trash.rs",
                ),
            ),
            (
                "runs",
                Module::Excluded("orchestration: the run index the Runs navigator reads"),
            ),
            (
                "schedules",
                Module::Excluded("orchestration: scheduled delegations"),
            ),
            ("session", Module::Excluded("data: what survives a restart")),
            (
                "session_backend",
                Module::Excluded("io: the terminal sessions' backend"),
            ),
            (
                "session_lanes",
                Module::Excluded("data: the terminal sessions' lane grouping"),
            ),
            ("snapshot_prompt", Module::Records(&["C-NAME-PROMPTS"])),
            ("tab", Module::Records(&["C-APP-CAPTION"])),
            (
                "tab_rules",
                Module::Excluded("data: which views may share or replace a tab"),
            ),
            (
                "task_events",
                Module::Excluded(
                    "io: one live tail per window on the Store's tasks-changed event, a trigger for the Tasks surfaces' own re-read; nothing runs on the frame",
                ),
            ),
            (
                "taskcounts",
                Module::Excluded(
                    "data: the task counts panel's state, drawn by the context column",
                ),
            ),
            (
                "tasks",
                Module::Excluded(
                    "orchestration: the task commands that need the workspace a view never holds",
                ),
            ),
            (
                "terminal_look",
                Module::Excluded("data: a terminal's resolved look"),
            ),
            ("trash", Module::Records(&["H-MAIN-VIEW"])),
            ("update_ui", Module::Records(&["C-UPDATE-PROMPTS"])),
            (
                "welcome_progress",
                Module::Excluded("data: the Welcome page's ticks"),
            ),
            ("workspace_controller", Module::Records(&["H-MAIN-VIEW"])),
            (
                "workspace_icon",
                Module::Excluded(
                    "hosting: opens koru-appearance-ui's emoji and color panel (C-EMOJI-COLOR-PANEL), which draws itself",
                ),
            ),
            ("workspace_menu", Module::Records(&["C-APP-MENUS"])),
            ("workspace_rename", Module::Records(&["C-NAME-PROMPTS"])),
            ("zoomlabel", Module::Records(&["C-APP-ZOOM-FLASH"])),
        ],
    },
    Root {
        owner: "koru",
        file: "apps/koru/src/welcome/mod.rs",
        own: &["C-APP-WELCOME"],
        modules: &[
            (
                "build",
                Module::Excluded(
                    "data: the build facts (release date, channel notes) the update surface reads; the page does not draw them",
                ),
            ),
            ("draw", Module::Records(&["C-APP-WELCOME"])),
            (
                "hints",
                Module::Excluded(
                    "data: the shortcut hint words of the Learn row, which is hidden in the product",
                ),
            ),
            ("layout", Module::Records(&["C-APP-WELCOME"])),
            (
                "mcp",
                Module::Excluded(
                    "data: the MCP command text and the agent choices the page's command field shows",
                ),
            ),
            ("rows", Module::Records(&["C-APP-WELCOME"])),
        ],
    },
    Root {
        owner: "koru",
        file: "apps/koru/src/manage.rs",
        own: &["C-MANAGE"],
        modules: &[
            ("accessibility", Module::Records(&["C-MANAGE"])),
            ("cloud", Module::Records(&["C-MANAGE-CLOUD"])),
            ("devices", Module::Records(&["C-MANAGE-DEVICES"])),
            ("dialogs", Module::Records(&["C-MANAGE"])),
            ("nav", Module::Records(&["C-MANAGE"])),
            ("new_profile", Module::Records(&["C-MANAGE"])),
            ("page", Module::Records(&["C-MANAGE"])),
            ("profile_page", Module::Records(&["C-MANAGE"])),
            ("profile_tabs", Module::Records(&["C-MANAGE"])),
            (
                "profiles",
                Module::Excluded(
                    "orchestration: ProfilesController, the Manage tab's Profile state, intents, effects and results; the words it produces are painted by the page records",
                ),
            ),
            ("recovery", Module::Records(&["C-MANAGE"])),
            ("sign_in", Module::Records(&["C-MANAGE"])),
            ("sync_modes", Module::Records(&["C-MANAGE"])),
            ("workspaces", Module::Records(&["C-MANAGE-WORKSPACES"])),
        ],
    },
    Root {
        owner: "koru",
        file: "apps/koru/src/trash/mod.rs",
        own: &["C-TRASH-PAGE"],
        modules: &[
            ("draw", Module::Records(&["C-TRASH-PAGE"])),
            (
                "menu",
                Module::Excluded(
                    "data: the Trash rows' and header's menu items, drawn by the container's context menu",
                ),
            ),
            ("view", Module::Records(&["C-TRASH-PAGE"])),
        ],
    },
    Root {
        owner: "koru",
        file: "apps/koru/src/feedback.rs",
        own: &["C-FEEDBACK-PAGE"],
        modules: &[
            (
                "crash_reports",
                Module::Excluded(
                    "io: picks the system's recent crash reports for Koru's own processes for the log attachment",
                ),
            ),
            (
                "draft",
                Module::Excluded("data: the unsent report kept for the session"),
            ),
            (
                "logs",
                Module::Excluded("io: zips the recent application logs"),
            ),
            (
                "outbox",
                Module::Excluded("io: the background send and its retry deadline"),
            ),
            (
                "submit",
                Module::Excluded(
                    "io: payload validation, screenshot compression and the HTTP transport",
                ),
            ),
        ],
    },
    Root {
        owner: "koru",
        file: "apps/koru/src/diff/mod.rs",
        own: &["C-VERSION-COMPARE"],
        modules: &[],
    },
    Root {
        owner: "koru",
        file: "apps/koru/src/canvas_view.rs",
        own: &["C-CANVAS-TAB"],
        modules: &[
            ("accessibility", Module::Records(&["C-CANVAS-TAB"])),
            ("agents", Module::Records(&["C-CANVAS-TAB"])),
            ("decor", Module::Records(&["C-CANVAS-TAB"])),
            ("dialog", Module::Records(&["C-CANVAS-TEXT-DIALOG"])),
            (
                "perform",
                Module::Excluded(
                    "orchestration: applies the canvas surface's requests to the canvas document",
                ),
            ),
        ],
    },
    Root {
        owner: "koru",
        file: "apps/koru/src/support/mod.rs",
        own: &[],
        modules: &[
            ("fab", Module::Records(&["C-SUPPORT-FAB"])),
            ("session", Module::Records(&["C-SUPPORT-VIEW"])),
            ("surface", Module::Records(&["C-SUPPORT-VIEW"])),
            (
                "url",
                Module::Excluded(
                    "data: the support page's URL, its navigation policy and the web engine's data directory",
                ),
            ),
            ("view", Module::Records(&["C-SUPPORT-VIEW"])),
        ],
    },
    Root {
        owner: "koru",
        file: "apps/koru/src/session_offer.rs",
        own: &["C-SESSION-OFFER"],
        modules: &[],
    },
    Root {
        owner: "koru",
        file: "apps/koru/src/settings_view.rs",
        own: &["H-APP-TAB-HOSTS"],
        modules: &[
            (
                "reader_link",
                Module::Excluded(
                    "io: the Settings page's one thread to the Store about the reader, and the pure mapping from its answer to koru-settings-ui's ReaderRow; draws nothing",
                ),
            ),
            ("reminders", Module::Records(&["C-REMINDER-SETTINGS"])),
            ("sync_pages", Module::Records(&["H-APP-TAB-HOSTS"])),
        ],
    },
    Root {
        owner: "koru",
        file: "apps/koru/src/manager_view.rs",
        own: &["C-POPOUT-CLOSE-DIALOG", "H-MANAGER-VIEW"],
        modules: &[],
    },
    Root {
        owner: "koru",
        file: "apps/koru/src/taskbar.rs",
        own: &["C-JUMP-LIST"],
        modules: &[("bots", Module::Records(&["C-JUMP-LIST"]))],
    },
    Root {
        owner: "koru",
        file: "apps/koru/src/mini_app.rs",
        own: &["C-MINI-APP", "C-DOCUMENT-HOST"],
        modules: &[
            ("artifact", Module::Records(&["C-MINI-APP"])),
            (
                "chrome",
                Module::Records(&["C-MINI-APP", "C-TASK-LIST-SELECTOR", "C-DOCUMENT-SEARCH"]),
            ),
            ("composition", Module::Records(&["C-COMPOSITION-HOST"])),
            (
                "declaration",
                Module::Excluded(
                    "data: the fixed catalog's declaration adapted to the app's bucket or list target, arrangement and document; draws nothing",
                ),
            ),
            ("pin", Module::Records(&["C-MINI-APP"])),
            (
                "refinement",
                Module::Records(&["C-MINI-APP", "C-TASK-LIST-SELECTOR"]),
            ),
        ],
    },
    Root {
        owner: "koru",
        file: "apps/koru/src/leaf.rs",
        own: &["H-APP-LEAF"],
        modules: &[(
            "find",
            Module::Excluded("test-only: #[cfg(test)] Find label-refresh regressions"),
        )],
    },
    Root {
        owner: "koru",
        file: "apps/koru/src/tasks_view/mod.rs",
        own: &["C-TASKS-VIEW"],
        modules: &[
            ("accessibility", Module::Records(&["C-TASKS-VIEW"])),
            ("body", Module::Records(&["C-TASKS-VIEW"])),
            ("capture", Module::Records(&["C-TASKS-VIEW"])),
            ("draw", Module::Records(&["C-TASKS-VIEW"])),
            (
                "echo",
                Module::Excluded(
                    "data: the optimistic echo of a task command (patches, count deltas, bucket membership) applied before the store answers; draws nothing",
                ),
            ),
            ("heading", Module::Records(&["C-TASKS-VIEW"])),
            (
                "landing",
                Module::Excluded(
                    "io: opening a task from search: one bounded query for that task and the pure choice of which Tasks page it lands on; draws nothing",
                ),
            ),
            ("menu", Module::Records(&["C-TASKS-VIEW"])),
            ("pickers", Module::Records(&["C-TASKS-VIEW"])),
            (
                "query",
                Module::Excluded(
                    "io: the store's tasks query, paging, filters and write waits the container runs; its row type TaskEntry is re-exported and recorded at the module root",
                ),
            ),
            (
                "rank",
                Module::Excluded("data: rank arithmetic for a drag reorder; draws nothing"),
            ),
            ("row", Module::Records(&["C-TASKS-VIEW"])),
            ("states", Module::Records(&["C-TASKS-VIEW"])),
            ("view", Module::Records(&["C-TASKS-VIEW"])),
            (
                "perf",
                Module::Excluded("test-only: #[cfg(test)] client-side baselines, ignored as a set"),
            ),
        ],
    },
    // Batch 4: the Store owns only operating-system surfaces; everything
    // else in it is the Store worker.
    Root {
        owner: "koru-store-server",
        file: "apps/koru-store-server/src/lib.rs",
        own: &[],
        modules: &[
            (
                "attributes",
                Module::Excluded("io: the attribute query service the daemon serves"),
            ),
            (
                "bot_peers",
                Module::Excluded(
                    "io: which linked devices count for this computer's Bots (the Bot client protocol's admission port); draws nothing",
                ),
            ),
            (
                "cli",
                Module::Excluded("orchestration: the Store's command line"),
            ),
            (
                "cloud_inspection",
                Module::Excluded(
                    "io: native inspection and edit of an exact Cloud copy; draws nothing",
                ),
            ),
            (
                "cloud_inspection_host",
                Module::Excluded("io: one selector-only inspection admission per native host"),
            ),
            (
                "console",
                Module::Excluded("io: attaching a console for the invocations that print"),
            ),
            (
                "daemon",
                Module::Excluded(
                    "orchestration: the Store worker, its typed jobs and the Cloud and blob drivers",
                ),
            ),
            (
                "derived",
                Module::Excluded("data: where the derived read model lives"),
            ),
            (
                "events_feed",
                Module::Excluded("io: the commit feed's exit into the events worker"),
            ),
            (
                "host",
                Module::Excluded("orchestration: the standalone process adapter main.rs calls"),
            ),
            ("log", Module::Records(&["C-STORE-FAILURE-DIALOG"])),
            (
                "previews",
                Module::Excluded("io: the Library's previews service"),
            ),
            (
                "projection",
                Module::Excluded("io: the projection layer beside the store"),
            ),
            (
                "readings",
                Module::Excluded(
                    "io: the Store's side of reading pictures and scanned files: the reader's install, supervision, requests, corrections and mirror; no window",
                ),
            ),
            (
                "replication",
                Module::Excluded(
                    "io: the adapter between the Store and the replication data plane",
                ),
            ),
            (
                "root_inspection",
                Module::Excluded("io: the read-only root-catalog inventory command"),
            ),
            (
                "search",
                Module::Excluded("io: the search index beside the read model"),
            ),
            (
                "store_backup",
                Module::Excluded(
                    "io: the one-file backup the tray's Backup item writes; its dialogs are C-STORE-TRAY",
                ),
            ),
            (
                "sync_control",
                Module::Excluded("io: the Store end of the Agent's replication control session"),
            ),
            (
                "systemdoc",
                Module::Excluded("data: where a workspace's system document is found"),
            ),
            (
                "tagnames",
                Module::Excluded("data: the tag names the search index reads"),
            ),
            ("tasks", Module::Excluded("io: the tasks query service")),
            ("tray", Module::Records(&["C-STORE-TRAY"])),
        ],
    },
    Root {
        owner: "koru-notification-owner",
        file: "apps/koru-notification-owner/src/main.rs",
        own: &["C-MAC-NOTIFICATION-OWNER"],
        modules: &[],
    },
];

/// Each baselined app file's modules against its classification, every
/// record it names owned by its app, and every app record reached from one.
#[test]
fn every_app_module_is_classified() {
    let mut reached: Vec<&str> = Vec::new();
    for root in ROOTS {
        let text = app_source(root.file)
            .unwrap_or_else(|| panic!("{} is not compiled into the drift checks", root.file));
        let listed: Vec<&str> = root.modules.iter().map(|(name, _)| *name).collect();
        assert_eq!(
            declared_modules(text),
            listed,
            "{}'s modules changed: classify the new one or drop the removed one",
            root.file
        );
        for (name, module) in root.modules {
            match module {
                Module::Records(records) => {
                    assert!(!records.is_empty(), "{}: {name} names no record", root.file);
                    reached.extend(records.iter().copied());
                }
                Module::Excluded(reason) => assert!(!reason.is_empty(), "{name}"),
            }
        }
        reached.extend(root.own.iter().copied());
        for id in root
            .own
            .iter()
            .chain(root.modules.iter().flat_map(|(_, m)| match m {
                Module::Records(records) => *records,
                Module::Excluded(_) => &[],
            }))
        {
            assert_eq!(entry(id).source.owner, root.owner, "{id} in {}", root.file);
        }
    }
    for record in catalog().filter(|e| owns(e.source.owner)) {
        assert!(
            reached.contains(&record.catalog_id),
            "{} is an app record no baselined module accounts for",
            record.catalog_id
        );
        assert!(
            matches!(record.kind, Kind::AppLocal | Kind::Support),
            "{}: an app record is app-local or support",
            record.catalog_id
        );
        assert!(
            is_app_file(record.source.file),
            "{}: {} is not an app file",
            record.catalog_id,
            record.source.file
        );
    }
}

/// The fixed catalog's five components, by the ID and name the parser
/// requires, in its order.
const FIXED_CATALOG_COMPONENTS: [(&str, &str); 5] = [
    ("root", "TaskDocument"),
    ("selector", "TaskListSelector"),
    ("tasks", "TaskCollection"),
    ("search", "DocumentSearch"),
    ("document", "DocumentHost"),
];

/// The fixed catalog's component names, which the A2UI claims check beside
/// the composition catalog's.
pub(super) fn fixed_catalog_names() -> impl Iterator<Item = &'static str> {
    FIXED_CATALOG_COMPONENTS.iter().map(|(_, name)| *name)
}

/// The fixed catalog is served by the workspace app's mini app: each of its
/// five components is claimed by exactly one app symbol, the catalog still
/// requires that component under that ID, and the host still builds it the
/// way the record says. `DocumentHost` is the composition catalog's too and
/// is claimed once for both.
#[test]
fn the_fixed_catalog_is_served_by_the_app_host() {
    for (id, name) in FIXED_CATALOG_COMPONENTS {
        assert!(
            FIXED_CATALOG.contains(&format!("(\"{id}\", \"{name}\")")),
            "the fixed catalog no longer requires {name} as `{id}`"
        );
        let claims: Vec<&str> = catalog()
            .filter(|e| owns(e.source.owner))
            .flat_map(symbols)
            .filter(|(_, a2ui, _)| *a2ui == A2ui::Component(name))
            .map(|(symbol, _, _)| symbol)
            .collect();
        assert_eq!(claims.len(), 1, "{name} is claimed by {claims:?}");
    }
    let mini_app = app_source("apps/koru/src/mini_app.rs").unwrap();
    let tasks = app_source("apps/koru/src/tasks_view/view.rs").unwrap();
    for (host, needle) in [
        // TaskCollection: the production Tasks view, without capture.
        (mini_app, "tasks: TasksView::new(target).collection_only(),"),
        (tasks, "pub(crate) fn collection_only(mut self) -> Self {"),
        // DocumentHost: a landed document becomes the retained Leaf.
        (mini_app, ".unwrap_or_else(|| Leaf::document(ws, root));"),
        (
            COMPOSITION_HOST,
            "model::NodeKind::DocumentHost { .. } => el::col(\"Document host\").fill(),",
        ),
        // TaskListSelector: the shared dropdown over the bucket and list menu.
        (
            MINI_APP_CHROME,
            "\"Task selector\" => Dropdown::new(&target_label)",
        ),
        (
            MINI_APP_CHROME,
            "pub fn open_selector(&mut self, target: RailTarget) {",
        ),
        // DocumentSearch: the shared search input and its floating results.
        (MINI_APP_CHROME, "InputStyle::search(),"),
        (
            MINI_APP_CHROME,
            "pub fn changed_query(&mut self, workspace: WorkspaceId) {",
        ),
    ] {
        assert!(
            host.contains(needle),
            "the mini app no longer reads `{needle}`"
        );
    }
}

/// What the app counts add up to, for the manifest's table.
pub(super) fn counts() -> Vec<(&'static str, usize)> {
    let modules: usize = ROOTS.iter().map(|root| root.modules.len()).sum();
    let excluded = ROOTS
        .iter()
        .flat_map(|root| root.modules)
        .filter(|(_, module)| matches!(module, Module::Excluded(_)))
        .count();
    let mut owners: Vec<&str> = ROOTS.iter().map(|root| root.owner).collect();
    owners.sort_unstable();
    owners.dedup();
    vec![
        ("app crates baselined", owners.len()),
        ("app source files", SOURCES.len()),
        ("app files baselined", ROOTS.len()),
        ("app modules classified", modules),
        ("app modules excluded", excluded),
        (
            "records: app crates",
            catalog().filter(|e| owns(e.source.owner)).count(),
        ),
    ]
}
