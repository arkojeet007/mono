// SPDX-License-Identifier: MPL-2.0

//! **What the Launcher is showing, named.** Each of these is worked out from
//! what the surface holds, never stored beside it, so it cannot disagree.

use crate::*;

/// Which of its two shapes the surface has.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LauncherFrame {
    /// A tab's whole page: a centred column, with room for a line about each
    /// thing that can be started.
    NewTab,
    /// The floating panel over whatever the person was doing.
    #[default]
    Compact,
}

/// Where the surface is, which decides what it offers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Hosted {
    /// A search box and nothing else.
    #[default]
    Plain,
    /// Inside Koru's window.
    InApp,
    /// Over whatever is on the screen, with no window of Koru's behind it.
    Everywhere,
}

/// What fills the surface under its search bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewMode {
    /// Waiting for the host to save something, or saying that it did.
    Progress,
    /// Nothing typed: what can be started, and what was opened lately.
    Home,
    /// Something typed: what was found, and what the words can become.
    Results,
    /// Choosing a shell or an agent's terminal.
    Picker,
    /// Writing a chat's first message in place.
    InlineChat,
    /// Writing a task in place.
    InlineTask,
    /// A pasted picture, file or long text, and what to do with it.
    PastedAttachment,
}

/// The panel floating over it, if one is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PopoverMode {
    /// The list a new task goes to.
    TaskListPicker,
    /// Completing a `#tag`.
    TagComplete,
    /// Choosing a `/key` filter or its value.
    AttrFilter,
    /// The calendar of a `/due` filter.
    DueCalendar,
    /// Where the search looks, and in what order it answers.
    ScopeSort,
    /// The workspace new things go to.
    DestinationWorkspace,
}

/// What the search field holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchFieldState {
    Empty,
    Typed,
    /// The last search, offered again and selected. Nobody typed it this time,
    /// so it names nothing new.
    Remembered,
    /// Words still being heard.
    Dictating,
}

impl LauncherSurface {
    pub fn view_mode(&self) -> ViewMode {
        if self.progress.is_some() {
            ViewMode::Progress
        } else if self.pasted.is_some() {
            ViewMode::PastedAttachment
        } else if self.query.is_empty() {
            ViewMode::Home
        } else {
            ViewMode::Results
        }
    }

    pub fn popover_mode(&self) -> Option<PopoverMode> {
        match self.menu {
            SearchMenu::None => None,
            SearchMenu::Tags => Some(PopoverMode::TagComplete),
            SearchMenu::Filters if self.temporal.is_some() => Some(PopoverMode::DueCalendar),
            SearchMenu::Filters => Some(PopoverMode::AttrFilter),
            SearchMenu::Destinations => Some(PopoverMode::DestinationWorkspace),
            SearchMenu::Sort | SearchMenu::Workspaces | SearchMenu::Profiles => {
                Some(PopoverMode::ScopeSort)
            }
        }
    }

    pub fn field_state(&self) -> SearchFieldState {
        if self.query.is_composing() {
            SearchFieldState::Dictating
        } else if self.query.is_empty() {
            SearchFieldState::Empty
        } else if self.remembered {
            SearchFieldState::Remembered
        } else {
            SearchFieldState::Typed
        }
    }

    /// The words the person typed this time, for what is made from them.
    pub(crate) fn typed_words(&self) -> Option<String> {
        let words = self.query.raw_text().trim();
        (self.field_state() == SearchFieldState::Typed
            && self.pasted.is_none()
            && !words.is_empty())
        .then(|| words.to_owned())
    }
}
