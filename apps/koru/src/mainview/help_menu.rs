// SPDX-License-Identifier: MPL-2.0

use super::*;
use crate::panes::explore::help::{self, Action, Model, OfferAction};
use koru_agent_wire::{UpdateChoice, UpdateStage};

#[cfg(test)]
mod tests;

impl MainView {
    /// Adopt whole reports before layout/input. Opening Help acknowledges
    /// the release notes; an active update offer keeps its own indication.
    pub(super) fn refresh_help(&mut self) {
        if let Some(rx) = self.help_headlines_rx.as_ref()
            && let Ok(answer) = rx.try_recv()
        {
            self.help_headlines = answer;
            self.help_headlines_rx = None;
        }
        // Fetch only when Help opens, and keep a successful list. A failed
        // attempt keeps this build's row and can retry on the next opening.
        if !self.help_releases_asked
            && self
                .explore
                .popover_is(crate::panes::explore::PopoverKind::Help)
        {
            self.help_releases_asked = true;
            self.help_releases_rx = Some(crate::whatsnew::fetch_releases_async());
        }
        if let Some(rx) = self.help_releases_rx.as_ref() {
            match rx.try_recv() {
                Ok(answer) => {
                    self.help_releases = answer;
                    self.help_releases_rx = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.help_releases_rx = None,
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        let report = self.updates.report();
        self.update_was_offered |= self.updates.was_offered()
            || report.as_ref().is_some_and(|r| {
                !r.version.trim().is_empty()
                    && matches!(
                        r.stage,
                        UpdateStage::Available
                            | UpdateStage::Downloading
                            | UpdateStage::Verifying
                            | UpdateStage::Ready
                            | UpdateStage::Installing
                            | UpdateStage::Deferred
                    )
            });
        let notes_unread =
            !self.help_notes_read && self.help_headlines.as_ref().is_some_and(|h| !h.is_empty());
        let headline = self.help_headlines.as_ref().and_then(|h| h.first());
        let current = self.explore.help_model();
        if current.report == report
            && current.was_offered == self.update_was_offered
            && current.notes_unread == notes_unread
            && current.headline.as_ref() == headline
            && current.releases == self.help_releases
        {
            return;
        }
        self.explore.set_help(Model {
            report,
            was_offered: self.update_was_offered,
            notes_unread,
            headline: headline.cloned(),
            releases: self.help_releases.clone(),
        });
    }

    pub(super) fn help_action(&mut self, action: Action) -> bool {
        self.refresh_help();
        match action {
            Action::Offer => self.help_offer_action(),
            Action::Current => {
                let url = crate::whatsnew::release_link(
                    koru_channel::build_info().version,
                    koru_channel::ReleaseChannel::of_this_build(),
                );
                self.help_notes_read = true;
                self.refresh_help();
                self.ask_pane(PaneRequest::OpenWebsite(url))
            }
            Action::Release(index) => {
                let Some(release) = self
                    .help_releases
                    .as_ref()
                    .and_then(|list| list.get(usize::from(index)))
                else {
                    return false;
                };
                let tag = release.version.as_ref().map(|v| format!("v{v}"));
                let url =
                    crate::whatsnew::app_link("release", Some(tag.as_deref().unwrap_or("nightly")));
                // The running build's notes are the ones the dot is about.
                if help::Model::is_running(release) {
                    self.help_notes_read = true;
                    self.refresh_help();
                }
                self.ask_pane(PaneRequest::OpenWebsite(url))
            }
            Action::Releases => {
                self.ask_pane(PaneRequest::OpenWebsite(crate::whatsnew::app_link(
                    "releases", None,
                )));
                true
            }
            Action::Feedback => {
                self.run_menu_action(MenuSubject::Help, MenuAction::HelpSendFeedback)
            }
            Action::GitHub => self.run_menu_action(MenuSubject::Help, MenuAction::HelpStarOnGitHub),
            Action::X => self.run_menu_action(
                MenuSubject::Help,
                MenuAction::HelpSocial(context_menu::Social::X),
            ),
        }
    }

    fn help_offer_action(&mut self) -> bool {
        let Some(report) = self.updates.report() else {
            return false;
        };
        let projection = help::project(Some(&report), self.update_was_offered, false);
        let Some(action) = projection.action else {
            return false;
        };
        if self.update_action_in_flight(report.stage) {
            return true;
        }
        match action {
            OfferAction::Download => self.update_consent(UpdateChoice::Download, report.stage),
            OfferAction::Manual => {
                if let Some(url) = report.download_url.as_deref() {
                    let _ = koru_editor::browser::open(url);
                }
            }
            OfferAction::Restart => {
                if self.updates.is_test_upgrade() {
                    self.window_request = Some(koru_window::WindowRequest::TestUpgrade);
                    self.update_action_pending = Some((report.stage, std::time::Instant::now()));
                } else {
                    self.update_consent(
                        UpdateChoice::Install {
                            session_generation: report.session_generation,
                        },
                        report.stage,
                    );
                }
            }
            OfferAction::Retry => self.update_consent(UpdateChoice::Retry, report.stage),
        }
        true
    }
}
