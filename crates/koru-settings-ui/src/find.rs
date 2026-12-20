// SPDX-License-Identifier: MPL-2.0

//! **Settings pages found by what is on them**, for a search outside Settings:
//! the Launcher, in the app and in the Agent, asks here so both find the same
//! pages by the same words.

use koru_i18n::{Key, Lang, t};

use crate::{PageId, Sections};

/// The pages about the account, which a host draws itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccountPage {
    Cloud,
    Devices,
    Profiles,
    Workspaces,
}

impl AccountPage {
    pub const ALL: [Self; 4] = [Self::Cloud, Self::Devices, Self::Profiles, Self::Workspaces];

    /// The page's identity as a [`PageId::Host`].
    pub const fn id(self) -> u128 {
        match self {
            Self::Cloud => 1,
            Self::Devices => 2,
            Self::Profiles => 3,
            Self::Workspaces => 4,
        }
    }

    pub fn label(self, lang: Lang) -> &'static str {
        t(
            lang,
            match self {
                Self::Cloud => Key::LchCloud,
                Self::Devices => Key::LchDevices,
                Self::Profiles => Key::WorkspacesProfiles,
                Self::Workspaces => Key::Workspaces,
            },
        )
    }

    /// What a person would type for what the page does. English words are
    /// matched in every language, as on the other pages.
    fn keywords(self) -> Key {
        match self {
            Self::Cloud => Key::LchCloudWords,
            Self::Devices => Key::LchDevicesWords,
            Self::Profiles => Key::LchProfilesWords,
            Self::Workspaces => Key::LchWorkspacesWords,
        }
    }

    pub fn matches(self, lang: Lang, query: &str) -> bool {
        let words = format!(
            "{} {} {} {}",
            self.label(lang),
            t(lang, self.keywords()),
            self.label(Lang::En),
            t(Lang::En, self.keywords()),
        )
        .to_lowercase();
        query
            .to_lowercase()
            .split_whitespace()
            .all(|word| words.contains(word))
    }
}

/// One page of Settings, wherever it is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FoundPage {
    Page(PageId),
    Account(AccountPage),
}

impl FoundPage {
    /// Every page a host with these `sections` shows; `cloud` is whether it has
    /// Koru Cloud's.
    pub fn all(sections: Sections, cloud: bool) -> impl Iterator<Item = Self> {
        sections.pages().into_iter().map(Self::Page).chain(
            AccountPage::ALL
                .into_iter()
                .filter(move |page| cloud || *page != AccountPage::Cloud)
                .map(Self::Account),
        )
    }

    /// What it is filed under when it is remembered as opened. **Stored**: a
    /// changed word loses what was remembered under the old one.
    pub fn token(self) -> &'static str {
        match self {
            Self::Page(page) => page.token(),
            Self::Account(AccountPage::Cloud) => "cloud",
            Self::Account(AccountPage::Devices) => "devices",
            Self::Account(AccountPage::Profiles) => "profiles",
            Self::Account(AccountPage::Workspaces) => "workspaces",
        }
    }

    pub fn from_token(token: &str) -> Option<Self> {
        PageId::ALL
            .into_iter()
            .map(Self::Page)
            .chain(AccountPage::ALL.into_iter().map(Self::Account))
            .find(|page| page.token() == token)
    }

    pub fn label(self, lang: Lang) -> &'static str {
        match self {
            Self::Page(page) => page.label(lang),
            Self::Account(page) => page.label(lang),
        }
    }

    /// Its name outside Settings: *Settings · Editor*.
    pub fn title(self, lang: Lang) -> String {
        koru_i18n::fill(t(lang, Key::LchSettingsPage), &[self.label(lang)])
    }

    pub fn matches(self, lang: Lang, query: &str) -> bool {
        match self {
            Self::Page(page) => page.matches(lang, query),
            Self::Account(page) => page.matches(lang, query),
        }
    }
}

/// The pages `query` is about. A page named by it comes before one that only
/// holds a setting it describes. Nothing typed finds nothing.
pub fn find_pages(sections: Sections, cloud: bool, lang: Lang, query: &str) -> Vec<FoundPage> {
    let query = query.trim();
    if query.is_empty() {
        return Vec::new();
    }
    let typed = query.to_lowercase();
    let mut found: Vec<FoundPage> = FoundPage::all(sections, cloud)
        .filter(|page| page.matches(lang, query))
        .collect();
    found.sort_by_key(|page| !page.label(lang).to_lowercase().starts_with(&typed));
    found
}

#[cfg(test)]
mod tests;
