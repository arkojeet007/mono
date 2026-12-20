// SPDX-License-Identifier: MPL-2.0

//! What becomes of something pasted into a Launcher of this window. What the
//! Store makes of it is pinned with a real one, in `koru-agent`.

use std::sync::mpsc::Sender;

use koru_search_ui::PngBitmap;
use koru_workspace::pasted::ImportWarningCode;
use winit::keyboard::{Key, NamedKey};

use super::*;
use crate::mainview::launcher::tests::{NONE, placed, press, surface};

fn picture() -> Pasted {
    Pasted::Picture(PngBitmap {
        width: 4,
        height: 3,
        bytes: b"a picture".to_vec(),
    })
}

/// A New Tab that holds a picture, or the panel over the window.
fn holding(panel: bool) -> (MainView, koru_workspace::Workspace) {
    let (mut v, w) = placed();
    v.open_new_tab();
    if panel {
        v.open_search();
    }
    surface(&mut v).attach(picture());
    (v, w)
}

fn held(v: &mut MainView) -> Arc<Pasted> {
    surface(v).pasted().expect("it is held")
}

/// Start to make what is held into `into`; what the Store says is the test's.
fn keep(v: &mut MainView, into: PastedUse) -> Sender<Ended> {
    let (tell, ended) = channel();
    let pasted = held(v);
    let mut keeping = v.keeping(pasted, into, String::new(), Disposition::CurrentWindow);
    keeping.ended = ended;
    v.wait_for(keeping);
    assert!(surface(v).is_saving());
    assert!(v.launcher_deadline().is_some(), "the window looks again");
    tell
}

fn refused() -> ImportWarning {
    ImportWarning {
        source: "movie.mkv".into(),
        subject: None,
        code: Some(ImportWarningCode::FileExceedsSizeLimit),
        arguments: vec!["movie.mkv".into()],
        message: String::new(),
    }
}

#[test]
fn files_are_said_to_be_saved_and_the_launcher_lets_go() {
    for panel in [false, true] {
        let (mut v, _w) = holding(panel);
        let tell = keep(&mut v, PastedUse::Files);
        assert!(!v.finish_waiting(Instant::now()), "not yet");
        let file = koru_core::DocumentId::new();
        let saved = Saved {
            files: vec![(file, "screenshot.png".into())],
            refused: vec![refused()],
            ..Saved::default()
        };
        tell.send(Ok(saved)).unwrap();
        assert!(v.finish_waiting(Instant::now()));
        let (toast, payload) = v.toast.take().expect("it is said");
        assert!(toast.message().contains("screenshot.png"));
        assert!(toast.message().contains("movie.mkv"), "and what was not");
        assert!(matches!(payload, ToastPayload::ShowFile(at) if at == file));
        assert!(v.search.is_none(), "the panel closes");
        let page = surface(&mut v);
        assert!(!page.is_saving() && page.pasted().is_none());
        assert!(v.launcher_deadline().is_none());
    }
}

#[test]
fn a_document_opens_once_it_is_saved() {
    let (mut v, _w) = holding(false);
    let title = "From the meeting".to_owned();
    let tell = keep(&mut v, PastedUse::Document { title });
    tell.send(Ok(Saved::default())).unwrap();
    v.finish_waiting(Instant::now());
    let asked = View::take_pane_request(&mut v);
    assert!(
        matches!(
            asked,
            Some(PaneRequest::Navigate {
                target: NavigationTarget::Document { .. },
                ..
            })
        ),
        "{asked:?}"
    );
}

/// Nothing is lost: it is where it was, with the reason over it.
#[test]
fn what_could_not_be_saved_is_still_in_the_launcher() {
    for (failure, says) in [
        (Failure::Refused(vec![refused()]), "movie.mkv"),
        (
            Failure::Failed(koru_store_core::Error::new(
                koru_store_core::errors::Code::WorkspaceNotFound,
                "gone",
            )),
            word(Word::LchPastedNotSaved),
        ),
    ] {
        let (mut v, _w) = holding(false);
        let tell = keep(&mut v, PastedUse::Files);
        tell.send(Err(failure)).unwrap();
        v.finish_waiting(Instant::now());
        let page = surface(&mut v);
        assert!(!page.is_saving() && page.pasted().is_some());
        assert!(page.warning().is_some_and(|warning| warning.contains(says)));
        assert!(v.toast.is_none());
    }
}

#[test]
fn escape_stops_waiting_and_keeps_it() {
    let (mut v, mut w) = holding(false);
    let tell = keep(&mut v, PastedUse::Files);
    press(&mut v, &mut w, &Key::Named(NamedKey::Escape), NONE);
    v.service_launchers();
    let page = surface(&mut v);
    assert!(!page.is_saving() && page.pasted().is_some());
    assert_eq!(page.warning(), Some(word(Word::LchPastedSavingStopped)));
    assert!(tell.send(Ok(Saved::default())).is_err(), "nobody listens");
}

/// No Store is bound to this window, as in one that is still starting.
#[test]
fn without_a_store_it_is_refused_at_once() {
    let (mut v, _w) = holding(false);
    let pasted = held(&mut v);
    let choice = Choice::Pasted {
        pasted,
        into: PastedUse::Files,
        note: String::new(),
    };
    assert!(!v.choose(choice, Disposition::CurrentWindow));
    let page = surface(&mut v);
    assert!(page.pasted().is_some() && page.warning().is_some());
}

/// The chat takes the New Tab's place with the note in its box, and the panel
/// comes back empty.
#[test]
fn a_chat_takes_it_with_the_note() {
    for panel in [false, true] {
        let (mut v, _w) = holding(panel);
        let choice = Choice::Pasted {
            pasted: held(&mut v),
            into: PastedUse::Chat,
            note: "what is this?".into(),
        };
        assert!(v.choose(choice, Disposition::CurrentWindow));
        assert!(v.search.is_none());
        let chat = v.tabs_mut().active_mut().view.chat_view_mut().unwrap();
        assert_eq!(chat.composer_text(), "what is this?");
        assert!(chat.dictation_surface_mut().waits_for_brought());
        if panel {
            v.open_search();
            assert!(surface(&mut v).pasted().is_none());
        }
    }
}
