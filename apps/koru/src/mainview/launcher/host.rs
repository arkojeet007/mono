// SPDX-License-Identifier: MPL-2.0

//! What the Launcher asks of this app while it draws: the crates that know
//! settings pages and terminal profiles are ones its own crate does not link.

use koru_api_client::{RecentItem, RecentKind};
use koru_search_ui::{LauncherHost, Place};
use koru_settings_ui::FoundPage;

/// The app's answers. It holds nothing: every one is in memory already.
pub(crate) struct WindowHost;

impl LauncherHost for WindowHost {
    fn settings(&self, query: &str) -> Vec<Place> {
        koru_settings_ui::find_pages(
            crate::settings_view::sections(),
            koru_features::cloud_sync(),
            koru_i18n::current(),
            query,
        )
        .into_iter()
        .map(crate::search::settings_place)
        .collect()
    }

    fn recent_name(&self, item: &RecentItem) -> Option<String> {
        match item.kind {
            RecentKind::Settings => {
                Some(FoundPage::from_token(&item.target_id)?.title(koru_i18n::current()))
            }
            RecentKind::Shell | RecentKind::AgentTerminal => {
                let index =
                    koru_session_profiles::built_in_profiles()
                        .iter()
                        .position(|profile| {
                            crate::terminal_prefs::agent_key(&profile.id) == item.target_id
                        })?;
                Some(crate::mainview::context_menu::terminal_profile_label(index))
            }
            _ => None,
        }
    }
}
