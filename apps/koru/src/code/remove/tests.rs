// SPDX-License-Identifier: MPL-2.0

use super::*;

fn sample_check_with_ignored() -> RemovalCheck {
    RemovalCheck {
        stops: Vec::new(),
        uncommitted: Vec::new(),
        ignored: vec![
            ".agents/skills.source".to_owned(),
            ".agents/skills/".to_owned(),
            ".claude/skills".to_owned(),
            "skills-lock.json".to_owned(),
        ],
        ignored_total: 4,
        unpublished: Vec::new(),
        branch_deletable: true,
        branch_name: Some("sliechti/runit".to_owned()),
    }
}

fn dialog_with_check(name: &str, path: &str, check: RemovalCheck) -> RemoveWorktreeDialog {
    let mut dialog =
        RemoveWorktreeDialog::loading(ProjectId::mint(), name.to_owned(), path.to_owned());
    dialog.apply_check(check);
    dialog
}

#[test]
fn ignored_files_and_warning_wrap_inside_panel_without_overlapping_controls() {
    let mut engine = TextEngine::new();
    let viewport = (1280.0, 800.0);
    let mut dialog = dialog_with_check(
        "sliechti/runit",
        "D:/work/orca-workspaces/koru-mono/runit",
        sample_check_with_ignored(),
    );

    let layout = dialog.compute_layout(&mut engine, viewport);
    let inner_left = layout.panel.x + PAD;
    let inner_right = layout.panel.x + layout.panel.w - PAD;
    let inner_w = inner_right - inner_left;

    // Every wrapped body paragraph fits inside the card's horizontal padding
    // and both long lines actually wrap onto multiple lines.
    assert_eq!(layout.body.len(), 2);
    for (text, _, rect) in &layout.body {
        assert!(rect.x >= inner_left - 0.01);
        assert!(rect.x + rect.w <= inner_right + 0.01);
        let shaped = engine.simple_layout_wrapped(text, theme::role::meta(), rect.w);
        assert!(
            shaped.width() <= inner_w + 0.5,
            "wrapped body line `{text}` overflowed inner_w ({} > {inner_w})",
            shaped.width()
        );
        assert!(
            shaped.lines().count() >= 2,
            "expected `{text}` to wrap across multiple lines at width {inner_w}"
        );
    }

    // Vertical stacking: title -> body paragraphs -> toggle -> action buttons,
    // with no overlap and all controls inside the panel.
    assert!(layout.body[0].2.y >= layout.title_rect.y + layout.title_rect.h);
    assert!(layout.body[1].2.y >= layout.body[0].2.y + layout.body[0].2.h);
    let last_body_bottom = layout.body[1].2.y + layout.body[1].2.h;

    let switch_rect = layout.toggle_switch.expect("branch toggle shown");
    let (_, label_rect) = layout.toggle_label.as_ref().expect("toggle label shown");
    assert!(switch_rect.y >= last_body_bottom);
    assert!(label_rect.x + label_rect.w <= inner_right + 0.01);
    let toggle_bottom = (switch_rect.y + switch_rect.h).max(label_rect.y + label_rect.h);

    let confirm_rect = layout.confirm_rect.expect("Remove button shown");
    assert!(layout.cancel_rect.y >= toggle_bottom + ACTIONS_TOP_GAP - 0.5);
    assert!(confirm_rect.y >= toggle_bottom + ACTIONS_TOP_GAP - 0.5);
    assert!(confirm_rect.x + confirm_rect.w <= inner_right + 0.01);
    assert!(layout.cancel_rect.x + layout.cancel_rect.w <= confirm_rect.x);
    assert!(confirm_rect.y + confirm_rect.h <= layout.panel.y + layout.panel.h - PAD + 0.01);

    // Draw with the inspector active: every KoruTextParagraph nests under
    // FloatingPanel and stays within the card's horizontal bounds.
    let frame = inspect::Frame::begin(
        1,
        Affine::IDENTITY,
        scene::rect(0.0, 0.0, viewport.0, viewport.1),
    );
    dialog.draw(&mut Scene::new(), Affine::IDENTITY, &mut engine, viewport);
    let snapshot = frame.finish();
    let panel_idx = snapshot
        .records
        .iter()
        .position(|r| r.name == "FloatingPanel")
        .expect("FloatingPanel recorded");
    let paragraphs: Vec<_> = snapshot
        .records
        .iter()
        .filter(|r| r.name == "KoruTextParagraph")
        .collect();
    // Title + 2 body paragraphs + toggle label = 4 wrapped paragraphs.
    assert_eq!(paragraphs.len(), 4);
    for para in &paragraphs {
        assert_eq!(para.parent, Some(panel_idx));
        assert!(para.bounds[0] as f32 >= inner_left - 0.5);
        assert!(para.bounds[2] as f32 <= inner_right + 0.5);
    }
    // Every rendered text run inside the dialog stays within the card's padding.
    let runs: Vec<_> = snapshot
        .records
        .iter()
        .filter(|r| r.name == "text run")
        .collect();
    assert!(!runs.is_empty());
    for run in runs {
        assert!(
            run.bounds[0] as f32 >= inner_left - 0.5 && run.bounds[2] as f32 <= inner_right + 0.5,
            "rendered text run {:?} overflowed [{inner_left}, {inner_right}]",
            run.bounds
        );
    }
}

#[test]
fn long_unbroken_branch_and_leftover_path_wrap_inside_panel() {
    let mut engine = TextEngine::new();
    let viewport = (1000.0, 700.0);
    let long_branch =
        "sliechti/extremely-long-unbroken-worktree-and-branch-name-that-would-overflow-500px";
    let mut check = sample_check_with_ignored();
    check.branch_name = Some(long_branch.to_owned());
    let dialog = dialog_with_check(long_branch, "D:/repo/.wt/x", check);

    let layout = dialog.compute_layout(&mut engine, viewport);
    let inner_right = layout.panel.x + layout.panel.w - PAD;
    let title_shaped =
        engine.simple_layout_wrapped(&layout.title, theme::role::title(), layout.title_rect.w);
    assert!(title_shaped.width() <= layout.title_rect.w + 0.5);
    assert!(title_shaped.lines().count() >= 2);

    let (toggle_text, label_rect) = layout.toggle_label.as_ref().expect("toggle label");
    let toggle_shaped = engine.simple_layout_wrapped(toggle_text, theme::role::row(), label_rect.w);
    assert!(toggle_shaped.width() <= label_rect.w + 0.5);
    assert!(toggle_shaped.lines().count() >= 2);
    assert!(label_rect.x + label_rect.w <= inner_right + 0.01);
    assert!(layout.cancel_rect.y >= label_rect.y + label_rect.h);

    // Leftover files state with a long unbroken path also wraps cleanly and
    // hides the delete-branch toggle.
    let long_path = "C:/Users/example/projects/koru-mono/worktrees/very-long-unbroken-directory-segment-without-any-spaces/sub";
    let mut remaining =
        RemoveWorktreeDialog::loading(ProjectId::mint(), "runit".to_owned(), long_path.to_owned());
    remaining.apply_check(sample_check_with_ignored());
    remaining.apply_failure("Access is denied while removing files".to_owned(), true);
    let rem_layout = remaining.compute_layout(&mut engine, viewport);
    assert!(rem_layout.toggle_switch.is_none());
    assert!(rem_layout.show_folder_rect.is_some());
    for (text, _, rect) in &rem_layout.body {
        let shaped = engine.simple_layout_wrapped(text, theme::role::meta(), rect.w);
        assert!(shaped.width() <= rect.w + 0.5);
    }
}

#[test]
fn pointer_press_uses_live_measured_layout_for_toggle_confirm_and_cancel() {
    let mut engine = TextEngine::new();
    let viewport = (1280.0, 800.0);
    let mut dialog = dialog_with_check(
        "sliechti/runit",
        "D:/work/koru/runit",
        sample_check_with_ignored(),
    );
    // Do NOT call draw first: pointer_press must still resolve exact live rects.
    let layout = dialog.compute_layout(&mut engine, viewport);
    let toggle_hit = layout.toggle_hit.expect("toggle hit rect");
    let confirm = layout.confirm_rect.expect("confirm rect");

    // Clicking the toggle label flips delete_branch and keeps dialog open.
    let action = dialog.pointer_press(
        &mut engine,
        toggle_hit.x + toggle_hit.w - 4.0,
        toggle_hit.y + toggle_hit.h * 0.5,
        viewport,
    );
    assert_eq!(action, RemoveDialogAction::Keep);
    assert!(dialog.delete_branch);

    // Clicking Remove confirms with delete_branch=true.
    let action = dialog.pointer_press(
        &mut engine,
        confirm.x + confirm.w * 0.5,
        confirm.y + confirm.h * 0.5,
        viewport,
    );
    assert!(matches!(
        action,
        RemoveDialogAction::Confirm {
            delete_branch: true,
            anyway: false,
            ..
        }
    ));

    // Clicking outside the panel cancels.
    assert_eq!(
        dialog.pointer_press(&mut engine, 2.0, 2.0, viewport),
        RemoveDialogAction::Cancel
    );
}

#[test]
fn short_viewport_keeps_panel_and_buttons_within_viewport() {
    let mut engine = TextEngine::new();
    let viewport = (440.0, 210.0);
    let mut check = sample_check_with_ignored();
    check.uncommitted = (0..8)
        .map(|i| format!("crates/koru-long/src/file_{i}.rs"))
        .collect();
    let mut dialog = dialog_with_check("sliechti/runit", "D:/repo/.wt/runit", check);

    let layout = dialog.compute_layout(&mut engine, viewport);
    assert!(layout.panel.w <= viewport.0);
    assert!(layout.panel.h <= viewport.1);
    assert!(layout.panel.x >= 0.0 && layout.panel.x + layout.panel.w <= viewport.0 + 0.01);
    assert!(layout.panel.y >= 0.0 && layout.panel.y + layout.panel.h <= viewport.1 + 0.01);
    let confirm = layout.confirm_rect.expect("Remove anyway button shown");
    assert!(confirm.y + confirm.h <= layout.panel.y + layout.panel.h);
    assert!(layout.content_clip.y + layout.content_clip.h <= confirm.y);

    // Must draw cleanly with clip active and no panic.
    dialog.draw(&mut Scene::new(), Affine::IDENTITY, &mut engine, viewport);
}
