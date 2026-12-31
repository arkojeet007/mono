// SPDX-License-Identifier: MPL-2.0

//! **Bots** in the workspace window (Bots P1.8): the navigator's view of the
//! person's own Bots in the window's workspace.
//!
//! The roster, and a Bot's tab ([`BotView`]): pressing a Bot opens or
//! focuses its tab, its header over its main conversation, and the header's
//! *Settings* opens the Bot's settings ([`settings`], S5). Its ⋯ archives
//! it or moves it to Trash, a conversation row moves one conversation to
//! Trash, the roster's Archived filter unarchives, and the window's Trash
//! restores ([`lifecycle`], [`trash`], S14). Its settings choose its agent's
//! model, effort, mode and Fast ([`catalog`], S6–S7). A Bot tab in create
//! mode is the full create form, and the roster lists creations that have
//! not finished, with Retry and Abandon ([`creation`], S8). Nothing offers a
//! control that would lead nowhere: there is no permanent delete of a Bot,
//! which is not built.
//!
//! **The first Bot** (QUESTIONS O155): with no Bot the main area embeds the
//! *New bot* create surface directly ([`view::new_bot`], its defaults in
//! [`first_bot`]); once Bots exist (or from another view), *New bot* opens the
//! same surface as a modal dialog over the window. Both ask for a name, a face
//! and where the Bot runs and create through the create form's own commands;
//! every Bot wears its face in its row and its tab's header ([`faces`]), moving
//! only while it works. A new Bot's empty main conversation opens on a greeting
//! and a two-step setup card ([`onboard`], [`view::onboard`]): a presentation
//! over the chat, never a message in it.
//!
//! Two rules it is built under, the Chats view's:
//!
//! - **Nothing touches the network on the window thread.** The Bot service is
//!   asked by [`link`]'s own thread; the window only folds what came back.
//!   Under `cfg(test)` there is no thread at all.
//! - **A hidden roster does no work.** It asks nothing and lays nothing out
//!   while another view is showing; being shown again asks once.

pub(crate) mod allowance;
pub(crate) mod artifacts;
pub(crate) mod catalog;
pub(crate) mod cloud_pods;
pub(crate) mod creation;
pub(crate) mod faces;

struct TabIndicator(bool, koru_draw::theme::Ink);
impl koru_draw::el::Leaf for TabIndicator {
    fn measure(&self, _: Option<f32>) -> (f32, f32) {
        (0., koru_draw::theme::BORDER_W as f32 * 2.)
    }
    fn paint(
        &self,
        scene: &mut vello::Scene,
        root: vello::kurbo::Affine,
        _: &mut koru_draw::text::TextEngine,
        at: koru_draw::geometry::Rect,
        cx: &koru_draw::el::FrameCx,
        _: koru_draw::el::ElState,
    ) {
        if self.0 {
            use koru_draw::scene;
            scene::fill(
                scene,
                root,
                self.1.of(cx.palette()),
                &scene::rect(at.x, at.y, at.w, at.h),
            );
        }
    }
}
pub(crate) mod first_bot;
pub(crate) mod labels;
pub(crate) mod library;
pub(crate) mod lifecycle;
pub(crate) mod link;
pub(crate) mod mentions;
pub(crate) mod metrics;
pub(crate) mod onboard;
pub(crate) mod queue;
pub(crate) mod roster;
pub(crate) mod routine_note;
pub(crate) mod routines;
pub(crate) mod settings;
pub(crate) mod stops;
pub(crate) mod team_pause;
pub(crate) mod trash;
pub(crate) mod view;

pub(crate) fn cloud_provider(provider: &str) -> bool {
    matches!(
        provider,
        "agent-grok" | "agent-claude" | "agent-codex" | "agent-opencode" | "agent-antigravity"
    )
}

/// Whether customer-visible Cloud Bots UI and placement watchers are enabled
/// for `channel`. Compiled into Windows builds by default, enabled on Internal
/// and Nightly, and kept off on Stable and Beta until launch.
pub(crate) fn cloud_enabled_on(channel: koru_channel::ReleaseChannel) -> bool {
    cfg!(all(windows, feature = "cloud-bot-preview"))
        && matches!(
            channel,
            koru_channel::ReleaseChannel::Internal | koru_channel::ReleaseChannel::Nightly
        )
}

/// Whether customer-visible Cloud Bots UI and placement watchers are enabled
/// for this build's release channel.
pub(crate) fn cloud_enabled() -> bool {
    cloud_enabled_on(koru_channel::ReleaseChannel::of_this_build())
}

#[cfg(test)]
mod cloud_gate_tests {
    use super::cloud_enabled_on;
    use koru_channel::ReleaseChannel;

    #[test]
    fn cloud_bots_enabled_only_on_windows_internal_and_nightly() {
        let compiled = cfg!(all(windows, feature = "cloud-bot-preview"));
        assert_eq!(cloud_enabled_on(ReleaseChannel::Internal), compiled);
        assert_eq!(cloud_enabled_on(ReleaseChannel::Nightly), compiled);
        assert!(!cloud_enabled_on(ReleaseChannel::Beta));
        assert!(!cloud_enabled_on(ReleaseChannel::Stable));
    }
}

pub(crate) use roster::BotsRoster;
pub(crate) use view::BotView;

/// **Whether this build shows Bots**: `koru_features::bots`, where the rule
/// is written once so a change of mind is one line, and where the Agent's
/// chat-link gate reads it too (`koru_features::chat_links`). Bots follow
/// **agents being enabled, and nothing else** (QUESTIONS O32, the owner's
/// answer, 2026-11-10): not the Koru AI switch, which shows the person's own
/// AI chat, and not the Agent-views preference (Bots ROADMAP P1.8: no flag
/// of its own). A Bot's tab and its conversation open wherever this answers
/// `true`; the window's Koru AI gates let a Bot's conversation through
/// (`mainview/bots.rs`, `MainView::chat_door_open`).
pub(crate) fn shown() -> bool {
    koru_features::bots()
}

#[cfg(test)]
pub(crate) mod tests;
