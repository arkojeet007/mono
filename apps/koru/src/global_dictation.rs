// SPDX-License-Identifier: MPL-2.0

//! **Dictation into other apps, as the Koru Agent last described it.**
//!
//! The Agent owns the machine-wide chord, so only it knows which one the
//! system gave it. It says so in `Push::GlobalDictation`, the link's reader
//! keeps the answer here, and Settings reads it when the count has moved.
//!
//! Kept for the process and not on the link, like the spelling preferences:
//! a Settings tab is built with no link in reach, and every window of this
//! process is told the same thing.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use koru_settings_ui::OtherApps;

static HELD: Mutex<Option<OtherApps>> = Mutex::new(None);
static SAID: AtomicU64 = AtomicU64::new(0);

/// What the Agent just said. `None` is an Agent that takes no machine-wide
/// input, which leaves nothing to draw.
///
/// **Counted even when nothing moved.** A chord another program holds leaves
/// the registered one as it was, and Settings is waiting to hear exactly that.
pub(crate) fn set(apps: Option<OtherApps>) {
    *HELD.lock().unwrap_or_else(|held| held.into_inner()) = apps;
    SAID.fetch_add(1, Ordering::AcqRel);
}

pub(crate) fn get() -> Option<OtherApps> {
    HELD.lock().unwrap_or_else(|held| held.into_inner()).clone()
}

/// How many times the Agent has said. An atomic compare when nothing moved.
pub(crate) fn said() -> u64 {
    SAID.load(Ordering::Acquire)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One test, because the answer is one per process.
    #[test]
    fn every_answer_is_counted_and_the_last_one_is_held() {
        let before = said();
        let apps = OtherApps {
            start_on_login: true,
            shortcut: Some("Ctrl+Alt+D".into()),
        };
        set(Some(apps.clone()));
        assert_eq!(get(), Some(apps.clone()));
        set(Some(apps));
        assert_eq!(
            said(),
            before + 2,
            "the same answer again is still an answer"
        );
        set(None);
        assert_eq!(get(), None);
    }
}
