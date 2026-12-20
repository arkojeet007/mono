// SPDX-License-Identifier: MPL-2.0

//! Chats that were not sent, and something being saved.

use super::everywhere::everywhere;
use super::*;
use crate::view::Press;

/// The Launcher over the screen, with two chats nobody took.
pub(crate) fn with_not_sent() -> LauncherSurface {
    let (mut surface, ids) = everywhere();
    surface.recents = Some(vec![a_recent(RecentKind::Document, Some(ids[0]), "Plan")]);
    let words = [
        "Summarize Q4 launch risks\nfrom Scout notes",
        "Draft release notes",
    ];
    surface.set_not_sent(
        words
            .into_iter()
            .enumerate()
            .map(|(at, words)| NotSent {
                id: format!("chat-{at}"),
                words: words.into(),
                workspace: ids[1],
            })
            .collect(),
    );
    surface
}

pub(crate) fn saving(surface: &mut LauncherSurface) {
    surface.set_progress(Some(Progress::Saving {
        title: "Saving “Plan” to Personal…".into(),
        detail: "This window closes once it is saved.".into(),
    }));
}

#[test]
fn chats_that_were_not_sent_come_first_and_are_sent_again() {
    let mut surface = with_not_sent();
    assert!(is_drawn(&mut surface, Press::Stop(Stop::NotSent(1))));
    assert_eq!(surface.current_stop(), Some(Stop::NotSent(0)));
    press(&mut surface, NamedKey::Enter);
    let again = |id: &str| Some(LauncherAction::SendAgain { id: id.into() });
    assert_eq!(surface.take_action(), again("chat-0"));
    press(&mut surface, NamedKey::ArrowDown);
    press(&mut surface, NamedKey::Enter);
    assert_eq!(surface.take_action(), again("chat-1"));
    let (x, y) = middle_of(&mut surface, Press::Stop(Stop::NotSent(0)));
    surface.mouse_down(x, y, false);
    assert_eq!(surface.take_action(), again("chat-0"));
}

/// The button inside the row throws the words away and does not open them.
#[test]
fn they_are_thrown_away_by_the_button_or_the_key() {
    let mut surface = with_not_sent();
    let away = |id: &str| Some(LauncherAction::ThrowAway { id: id.into() });
    let (x, y) = middle_of(&mut surface, Press::ThrowAway(1));
    surface.mouse_down(x, y, false);
    assert_eq!(surface.take_action(), away("chat-1"));
    press(&mut surface, NamedKey::Delete);
    assert_eq!(surface.take_action(), away("chat-0"));
    // On anything else the key edits the empty box, which is nothing.
    surface.select(Stop::New(NewItem::Chat));
    press(&mut surface, NamedKey::Delete);
    assert_eq!(surface.take_action(), None);
}

#[test]
fn searching_and_escape_leave_them_alone() {
    let mut surface = with_not_sent();
    set_query(&mut surface, "plan");
    assert!(!is_drawn(&mut surface, Press::Stop(Stop::NotSent(0))));
    press(&mut surface, NamedKey::Escape);
    assert!(is_drawn(&mut surface, Press::Stop(Stop::NotSent(0))));
    press(&mut surface, NamedKey::Escape);
    assert_eq!(surface.take_window_request(), Some(WindowRequest::Close));
    assert_eq!(surface.take_action(), None);
    assert_eq!(surface.not_sent.len(), 2);
}

/// While something is being saved nothing answers but the way to stop it, and
/// the words are there again afterwards.
#[test]
fn a_save_can_be_stopped_and_nothing_else_done() {
    let (mut surface, _) = everywhere();
    set_query(&mut surface, "Plan");
    saving(&mut surface);
    assert!(surface.is_saving());
    assert_eq!(surface.view_mode(), ViewMode::Progress);
    press(&mut surface, NamedKey::Enter);
    press(&mut surface, NamedKey::ArrowDown);
    surface.key(
        &Key::Character("x".into()),
        Some("x"),
        ModifiersState::empty(),
    );
    chord(&mut surface, "d");
    surface.mouse_down(30.0, 20.0, false);
    assert!(!surface.begin_dictation());
    assert_eq!(surface.take_action(), None);
    assert_eq!(surface.query.raw_text(), "Plan");

    press(&mut surface, NamedKey::Escape);
    assert_eq!(surface.take_action(), Some(LauncherAction::StopSaving));
    assert_eq!(surface.take_window_request(), None);
    let (x, y) = middle_of(&mut surface, Press::StopSaving);
    surface.mouse_down(x, y, false);
    assert_eq!(surface.take_action(), Some(LauncherAction::StopSaving));

    surface.set_progress(None);
    assert_eq!(surface.view_mode(), ViewMode::Results);
    assert!(!is_drawn(&mut surface, Press::StopSaving));
}

#[test]
fn any_key_puts_a_notice_away() {
    let (mut surface, _) = everywhere();
    surface.set_progress(Some(Progress::Said {
        glyph: icons::CHECK,
        words: "Saved to Inbox".into(),
    }));
    assert!(!surface.is_saving());
    press(&mut surface, NamedKey::ArrowDown);
    assert_eq!(surface.take_window_request(), Some(WindowRequest::Close));
    surface.mouse_down(30.0, 100.0, false);
    assert_eq!(surface.take_window_request(), Some(WindowRequest::Close));
}
