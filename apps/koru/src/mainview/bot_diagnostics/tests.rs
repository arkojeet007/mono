// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::mainview::harness::on_document;
use koru_workspace_host::{PaneRequest, View};
use std::path::PathBuf;
use winit::keyboard::{Key as Input, ModifiersState, NamedKey};

#[test]
fn suggested_report_name_uses_the_bot_name_and_fits_one_path_component() {
    assert_eq!(suggested_filename("Deep"), "Deep-koru-bot-diagnostics.json");
    let name = suggested_filename("../深/い:*");
    assert_eq!(name, "深い-koru-bot-diagnostics.json");
    let long = suggested_filename(&"🪴".repeat(120));
    assert!(long.len() <= 255 && long.ends_with("-koru-bot-diagnostics.json"));
}

#[test]
fn saved_diagnostics_file_and_folder_actions_use_the_selected_path() {
    let (mut view, mut workspace) = on_document();
    let selected = PathBuf::from("custom folder").join("Rapport été.json");
    for index in 0..2 {
        let (tx, rx) = std::sync::mpsc::channel();
        view.bot_diagnostic_save = Some(rx);
        assert!(!view.maintain_bot_diagnostic_save());
        tx.send(Ok(selected.clone())).unwrap();
        assert!(view.maintain_bot_diagnostic_save());
        let (toast, _) = view.toast.as_ref().unwrap();
        assert_eq!(toast.line_sentence(), Some("Rapport été.json"));
        assert_eq!(toast.line_actions().len(), 2);
        assert_eq!(
            toast.line_actions()[1],
            t(crate::format::lang(), koru_ai_ui::reveal_label_key())
        );
        if index == 0 {
            let content = view.regions.content;
            let floor = view.toast_floor();
            let (x, y) = toast.line_rects(&mut view.engine, content, floor)[0].centre();
            assert!(view.mouse_down(&mut workspace.ws, x, y, false));
        } else {
            for key in [NamedKey::F6, NamedKey::ArrowRight, NamedKey::Enter] {
                assert!(view.key(
                    &mut workspace.ws,
                    &Input::Named(key),
                    None,
                    ModifiersState::empty()
                ));
            }
            assert!(view.toast_line_focus().is_none());
        }
        let request = std::iter::from_fn(|| view.take_pane_request())
            .find(|r| {
                matches!(
                    r,
                    PaneRequest::OpenSavedPath(_) | PaneRequest::RevealPath(_)
                )
            })
            .unwrap();
        match request {
            PaneRequest::OpenSavedPath(path) if index == 0 => assert_eq!(path, selected),
            PaneRequest::RevealPath(path) if index == 1 => assert_eq!(path, selected),
            PaneRequest::OpenSavedPath(path) if index == 1 => {
                assert_eq!(Some(path.as_path()), selected.parent())
            }
            other => panic!("unexpected diagnostics action: {other:?}"),
        }
        assert!(view.toast.is_none());
        assert!(!view.maintain_bot_diagnostic_save());
    }
}

#[test]
fn canceled_or_failed_diagnostics_have_no_file_actions() {
    let (mut view, _) = on_document();
    assert!(!view.maintain_bot_diagnostic_save());
    assert!(view.toast.is_none());
    for disconnected in [false, true] {
        let (tx, rx) = std::sync::mpsc::channel();
        view.bot_diagnostic_save = Some(rx);
        if !disconnected {
            tx.send(Err("Save failed".into())).unwrap();
        }
        drop(tx);
        assert!(view.maintain_bot_diagnostic_save());
        let (toast, _) = view.toast.as_ref().unwrap();
        assert_eq!(
            toast.message(),
            t(crate::format::lang(), Key::AssignmentArtifactSaveFailed)
        );
        assert!(toast.line_actions().is_empty());
        assert!(!view.press_toast_line(0));
    }
}

#[test]
fn report_is_bounded_scoped_and_excludes_content_and_unknown_codes() {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE threads(id TEXT,kind TEXT);
        CREATE TABLE room_floor(thread TEXT);
        CREATE TABLE turns(id INTEGER PRIMARY KEY, bot TEXT, thread TEXT, created_at_ms INTEGER, state TEXT, details BLOB);
        INSERT INTO threads VALUES ('private-title','conversation');
        INSERT INTO room_floor VALUES ('private-title');
        INSERT INTO turns VALUES (1,'other','private-title',999,'answered','{}');").unwrap();
    let bot = BotId::mint();
    for n in 1..=101 {
        let code = match n {
            101 => "provider",
            100 => "rate_limited",
            99 => "quota_exceeded",
            98 => "provider_overloaded",
            97 => "model_unavailable",
            _ => "private-error",
        };
        let details = json!({"setup_failure": code,
            "account":"private-account", "prompt":"private-message", "run_stats":{"active_ms":5240}});
        db.execute(
            "INSERT INTO turns(bot,thread,created_at_ms,state,details)
            VALUES (?1,'private-title',?2,'stopped',?3)",
            rusqlite::params![
                bot.as_uuid().to_string(),
                n,
                details.to_string().into_bytes()
            ],
        )
        .unwrap();
    }
    let rows = recent(&db, bot).unwrap();
    assert_eq!(rows.len(), 100);
    assert_eq!(
        rows[0],
        json!({"started_at_ms":101,"channel":"room","state":"stopped",
        "setup_failure":"provider","active_ms":5240})
    );
    assert_eq!(rows[1]["setup_failure"], "rate_limited");
    assert_eq!(rows[2]["setup_failure"], "quota_exceeded");
    assert_eq!(rows[3]["setup_failure"], "provider_overloaded");
    assert_eq!(rows[4]["setup_failure"], "model_unavailable");
    assert_eq!(rows[5]["setup_failure"], "other");
    assert!(!serde_json::to_string(&rows).unwrap().contains("private"));
}
