// SPDX-License-Identifier: MPL-2.0

//! **The surface that owns everything beneath it**, while one is standing.
//!
//! Two shapes, and the difference matters:
//!
//! - **A context menu** — the right-click menu, the caption's overflow, a tab's
//!   `…`, and their submenus. Its rows are projected in full, because a menu
//!   *is* a list of things to choose, and a client that could see one but not
//!   read it would be worse off than one that saw nothing.
//! - **Everything else in the blocker table** — the confirmations, the error
//!   dialog, the prompts, the import preview, the reminder surfaces. A named
//!   `Dialog` node that takes focus, and no contents. Projecting those forms is
//!   real work with its own owners (U0.1 does onboarding's, 1b.4 does
//!   persistence's), and a node with a name says *a dialog is here* honestly,
//!   rather than leaving a screen reader on a window whose keyboard has been
//!   taken by something it cannot see. Recorded in
//!   `docs/features/accessibility/README.md`.
//!
//! **The window's own confirmation** (`MainView::confirm`) is the one dialog
//! of that table projected with its answers: its question as its name, and
//! each answer a button, **the one Enter presses marked as the default**
//! (`Role::DefaultButton`, from `Confirm::default_action`) — so a person
//! who cannot see the ring hears whether Enter cancels or confirms, which
//! the Bots' Archive and Trash questions now decide by what they would stop
//! (QUESTIONS O46). A click answers as a press does.
//!
//! ## Instance identity, and the stale action it refuses
//!
//! A menu's rows are fixed to a subject when it opens: *the tab menu* over tab
//! 3 and *the tab menu* over tab 5 are two different lists. So a row's identity
//! comes out of the block `ContextMenu::instance` reserved when the menu opened
//! — never reused, and never inherited. Close the menu and its nodes leave the
//! published tree, so a request queued against one resolves to nothing and the
//! host counts it refused; reopen and the successor holds different numbers, so
//! it cannot pick the request up either. That is the mechanism §5 asks for,
//! and it is why the identity is not the subject, the label, or the position.
//!
//! ## The keys are the menu's own
//!
//! A row is chosen by putting the menu's highlight on it and pressing Enter —
//! literally: [`MainView::menu_key`] with `NamedKey::Enter`. Submenu depth, the
//! enabled test, closing the popover behind a workspace-switcher row and
//! `run_menu_action` are all reached through it, because they were all already
//! there.

use accesskit::{Action, Role};
use koru_i18n::{Key, t};
use koru_ui::MenuItem;
use koru_workspace_host::accessibility::{ControlPart, Occurrence, SemanticNode};
use koru_workspace_host::routing::Blockers;

use super::{MENU, SHELL, Shell, instance_of, parts};
use crate::mainview::MainView;
use crate::mainview::context_menu::{self, ContextMenu};

/// Which of the three live menus a request is about. A nested flyout sits on a
/// submenu sits on the menu, and that is the order `menu_key` answers in.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
enum Level {
    Root,
    Sub,
    Nested,
}

/// One row of a menu, addressed the way a client has to address it: by reading
/// the tree.
const ITEM: ControlPart = ControlPart::new("item");

/// The window's confirmation's answers, by what each answers — never by its
/// label or its place.
const CONFIRM_CANCEL: ControlPart = ControlPart::new("confirm-cancel");
const CONFIRM_ALTERNATIVE: ControlPart = ControlPart::new("confirm-alternative");
const CONFIRM_ANSWER: ControlPart = ControlPart::new("confirm-answer");
/// The question's body, as text a reader walks before the answers.
const CONFIRM_BODY: ControlPart = ControlPart::new("confirm-body");
const CONFIRM_OPTION: &str = "confirm-option";
pub(super) fn confirm_option(view: &MainView, target: Occurrence) -> Option<usize> {
    if view.blockers() != Blockers::Modal(koru_workspace_host::routing::ModalKind::Confirm)
        || target.part != ITEM
    {
        return None;
    }
    usize::try_from(instance_of(target, CONFIRM_OPTION)?).ok()
}

fn answer_part(outcome: koru_ui::confirm::Outcome) -> Option<ControlPart> {
    use koru_ui::confirm::Outcome;
    match outcome {
        Outcome::Cancel => Some(CONFIRM_CANCEL),
        Outcome::Alternative => Some(CONFIRM_ALTERNATIVE),
        Outcome::Confirm => Some(CONFIRM_ANSWER),
        Outcome::Keep => None,
    }
}

impl MainView {
    /// The blocking surface, alone.
    pub(super) fn blocker_semantics(&self, cx: &Shell, blockers: Blockers) -> SemanticNode {
        if blockers == Blockers::Prompt(koru_workspace_host::routing::PromptKind::NewDocument)
            && let Some(node) = self.directory_name_semantics(cx)
        {
            return node;
        }
        if blockers == Blockers::Modal(koru_workspace_host::routing::ModalKind::Confirm)
            && let Some(node) = self.directory_modal_semantics(cx)
        {
            return node;
        }
        if blockers == Blockers::Prompt(koru_workspace_host::routing::PromptKind::Delegate)
            && let Some(node) = self
                .assignment_semantics(cx)
                .or_else(|| self.artifact_semantics(cx, true))
                .or_else(|| self.routine_creation_semantics(cx))
        {
            return node;
        }
        if blockers == Blockers::Modal(koru_workspace_host::routing::ModalKind::ContextMenu)
            && let Some(menu) = self.pin_menu_semantics(cx)
        {
            return menu;
        }
        if blockers == Blockers::Modal(koru_workspace_host::routing::ModalKind::Confirm)
            && let Some(offer) = &self.file_paste
        {
            return SemanticNode::new(cx.surface(SHELL, blocker_part(blockers)), Role::Dialog)
                .with_label(format!(
                    "{} {} {}",
                    offer.dialog.title(),
                    offer.dialog.body(),
                    offer.dialog.labels().join(". ")
                ))
                .with_bounds(koru_draw::geometry::Rect::new(
                    0.0,
                    0.0,
                    cx.viewport.0,
                    cx.viewport.1,
                ))
                .modal();
        }
        if blockers == Blockers::Modal(koru_workspace_host::routing::ModalKind::Confirm)
            && let Some(dialog) = self.workspace_controller.borrow().dialog()
        {
            return SemanticNode::new(cx.surface(SHELL, blocker_part(blockers)), Role::Dialog)
                .with_label(format!("{} {}", dialog.title(), dialog.body()))
                .with_bounds(koru_draw::geometry::Rect::new(
                    0.0,
                    0.0,
                    cx.viewport.0,
                    cx.viewport.1,
                ))
                .modal();
        }
        if blockers == Blockers::Modal(koru_workspace_host::routing::ModalKind::Confirm)
            && let Some(node) = self.confirm_semantics(cx, blockers)
        {
            return node;
        }
        if let Some(node) = self.menu_semantics(cx) {
            return node;
        }
        // The place chooser is a menu of five, projected in full like one.
        if blockers == Blockers::Modal(koru_workspace_host::routing::ModalKind::PlaceChooser)
            && let Some(node) = self.place_chooser_semantics(cx)
        {
            return node;
        }
        // The search panel: its box, its tiles and its rows.
        if blockers == Blockers::Prompt(koru_workspace_host::routing::PromptKind::Search)
            && let Some(node) = self.search_panel_semantics(cx, blocker_part(blockers))
        {
            return node;
        }
        // The New bot dialog is projected in full (Bots, O155): its name
        // field, its faces, where it runs and its buttons.
        if blockers == Blockers::Modal(koru_workspace_host::routing::ModalKind::NewBot)
            && let Some(node) = self.new_bot_semantics(cx)
        {
            return node;
        }
        // The font picker is projected in full: a search field, the families
        // on screen and the toggle, not a hollow dialog.
        if blockers == Blockers::Prompt(koru_workspace_host::routing::PromptKind::FontPicker)
            && let Some(node) = self.font_picker_semantics(cx)
        {
            return node;
        }
        // The reminder popover is the second surface projected in full rather
        // than named and left hollow: setting, correcting and revisiting a
        // reminder is the whole of A3, and a dialog a person cannot see the
        // inside of closes no gate. Plan 2.2 owns it; see `reminders.rs`.
        //
        // **Only when it is the thing standing.** The bell's All-Reminders
        // overlay sits *above* it in the blocker table, so a popover left open
        // underneath one must not be published as though it had the keyboard.
        if is_reminder_popover(blockers)
            && let Some(node) = self.reminder_popover_semantics(cx)
        {
            return node;
        }
        // The media viewer is projected in full too: its name, a picture's
        // size, the zoom and its buttons, rather than an empty dialog.
        if blockers == Blockers::Modal(koru_workspace_host::routing::ModalKind::BotWork)
            && let Some(node) = self.bot_work_semantics(cx)
        {
            return node;
        }
        if blockers == Blockers::Modal(koru_workspace_host::routing::ModalKind::MediaViewer)
            && let Some(semantics) = self.media_viewer_semantics(cx)
        {
            return super::viewer::project(
                cx,
                cx.surface(SHELL, blocker_part(blockers)),
                semantics,
            );
        }
        // **The part says which kind it is**, in the code's own keyword:
        // `koru:w1/v1/s:shell#confirm`. That is an identity a client and an
        // acceptance check can match on and it is the same in every language,
        // while the *name* a person hears is the localized word above it.
        SemanticNode::new(cx.surface(SHELL, blocker_part(blockers)), Role::Dialog)
            .with_label(t(cx.lang, Key::A11yDialog))
            .with_bounds(koru_draw::geometry::Rect::new(
                0.0,
                0.0,
                cx.viewport.0,
                cx.viewport.1,
            ))
            .modal()
    }

    /// Where the keyboard is while a blocker is up.
    ///
    /// The menu's own highlight — the thing its arrows move and its rows are
    /// drawn from — rather than a second idea of focus.
    pub(super) fn blocker_focus(&self, cx: &Shell, blockers: Blockers) -> Occurrence {
        if blockers == Blockers::Modal(koru_workspace_host::routing::ModalKind::Confirm)
            && let Some(i) = self.confirm.as_ref().and_then(|(d, _)| d.focused_option())
        {
            return cx.instance(CONFIRM_OPTION, i as u64, ITEM);
        }
        if blockers == Blockers::Prompt(koru_workspace_host::routing::PromptKind::Delegate)
            && let Some(node) = self
                .assignment_focus(cx)
                .or_else(|| self.artifact_focus(cx, true))
                .or_else(|| self.routine_creation_focus(cx))
        {
            return node;
        }
        if blockers == Blockers::Modal(koru_workspace_host::routing::ModalKind::ContextMenu)
            && let Some(focus) = self.pin_menu_focus(cx)
        {
            return focus;
        }
        if blockers == Blockers::Prompt(koru_workspace_host::routing::PromptKind::NewDocument)
            && let Some(target) = self.directory_name_focus(cx)
        {
            return target;
        }
        if blockers == Blockers::Modal(koru_workspace_host::routing::ModalKind::Confirm)
            && let Some(focus) = self.directory_modal_focus(cx)
        {
            return focus;
        }
        // Innermost first: the flyout has the keys while it is up.
        for (_, menu) in self.live_menus().into_iter().rev() {
            let Some(menu) = menu else { continue };
            return match menu.hover {
                Some(index) => cx.instance(MENU, menu.row_instance(index), ITEM),
                None => cx.instance(MENU, menu.instance, parts::ROOT),
            };
        }
        if blockers == Blockers::Modal(koru_workspace_host::routing::ModalKind::PlaceChooser)
            && let Some(occurrence) = self.place_chooser_focus(cx)
        {
            return occurrence;
        }
        if blockers == Blockers::Prompt(koru_workspace_host::routing::PromptKind::Search)
            && let Some(occurrence) = self.search_panel_focus(cx)
        {
            return occurrence;
        }
        if blockers == Blockers::Prompt(koru_workspace_host::routing::PromptKind::FontPicker)
            && let Some(occurrence) = self.font_picker_focus(cx)
        {
            return occurrence;
        }
        if blockers == Blockers::Modal(koru_workspace_host::routing::ModalKind::NewBot)
            && let Some(occurrence) = self.new_bot_focus(cx)
        {
            return occurrence;
        }
        // The reminder popover's own focus, which is the state its arrows move
        // and its ring is painted from.
        if is_reminder_popover(blockers)
            && let Some(occurrence) = self.reminder_focus(cx)
        {
            return occurrence;
        }
        if blockers == Blockers::Modal(koru_workspace_host::routing::ModalKind::BotWork)
            && let Some(focus) = self.bot_work_focus(cx)
        {
            return focus;
        }
        cx.surface(SHELL, blocker_part(blockers))
    }

    /// **The window's confirmation, with its answers**: the question as the
    /// dialog's name and its body as its description; each answer a button
    /// at the rectangle it is drawn at, the one Enter presses now
    /// (`Confirm::default_action`) a `DefaultButton`. A dialog declaring no
    /// default marks none.
    fn confirm_semantics(&self, cx: &Shell, blockers: Blockers) -> Option<SemanticNode> {
        let (dialog, _) = self.confirm.as_ref()?;
        let default = dialog.default_action();
        let (answers, body_rect) = crate::input_engine::with(|engine| {
            (
                dialog.answers(engine, cx.viewport),
                dialog.body_rect(engine, cx.viewport),
            )
        });
        // **The body is text in the dialog**, before its answers, as well as
        // the dialog's description: `accesskit_windows` maps a description
        // to UIA's FullDescription, which a client asking for HelpText — and
        // a reader walking the dialog — never reads (the first window run
        // found the question's words missing).
        let body = (!dialog.body().trim().is_empty()).then(|| {
            SemanticNode::new(cx.surface(SHELL, CONFIRM_BODY), Role::Label)
                .with_label(dialog.description().into_owned())
                .with_bounds(body_rect)
        });
        let buttons = answers.into_iter().filter_map(|(outcome, label, rect)| {
            let role = if default == Some(outcome) {
                Role::DefaultButton
            } else {
                Role::Button
            };
            Some(
                SemanticNode::new(cx.surface(SHELL, answer_part(outcome)?), role)
                    .disabled(
                        outcome == koru_ui::confirm::Outcome::Confirm && !dialog.confirm_enabled(),
                    )
                    .with_label(label)
                    .with_bounds(rect)
                    .with_action(Action::Click),
            )
        });
        let controls =
            crate::input_engine::with(|engine| dialog.option_controls(engine, cx.viewport));
        let options = controls
            .into_iter()
            .enumerate()
            .map(|(i, (label, state, rect))| {
                let role = if dialog.is_choice(i) {
                    Role::RadioButton
                } else if state.is_some() {
                    Role::CheckBox
                } else {
                    Role::Button
                };
                let node = SemanticNode::new(cx.instance(CONFIRM_OPTION, i as u64, ITEM), role)
                    .disabled(!dialog.option_enabled(i))
                    .with_label(label)
                    .with_bounds(rect)
                    .with_action(Action::Click);
                if let Some(on) = state {
                    node.with_toggled(on)
                } else {
                    node
                }
            });
        let children: Vec<SemanticNode> = body.into_iter().chain(options).chain(buttons).collect();
        Some(
            SemanticNode::new(cx.surface(SHELL, blocker_part(blockers)), Role::Dialog)
                .with_label(dialog.title())
                .with_description(dialog.description().into_owned())
                .with_bounds(koru_draw::geometry::Rect::new(
                    0.0,
                    0.0,
                    cx.viewport.0,
                    cx.viewport.1,
                ))
                .modal()
                .with_children(children),
        )
    }

    /// The three menu levels, outermost first. `None` for a level that is not
    /// standing, so a caller can walk the stack in either direction.
    fn live_menus(&self) -> [(Level, Option<&ContextMenu>); 3] {
        [
            (Level::Root, self.menu.as_ref()),
            (Level::Sub, self.submenu.as_ref().map(|(_, m)| m)),
            (Level::Nested, self.nested.as_ref().map(|(_, m)| m)),
        ]
    }

    /// The open menu, its submenu and its flyout, as one nested tree.
    fn menu_semantics(&self, cx: &Shell) -> Option<SemanticNode> {
        let root = self.menu.as_ref()?;
        let mut node = self.one_menu(cx, root);
        // A submenu is a peer field rather than a child of the menu — see
        // `MainView::submenu`'s note — but to a client it *is* a child, and
        // that is what keeps a reader inside the surface holding the keyboard.
        if let Some((_, sub)) = self.submenu.as_ref() {
            let mut sub_node = self.one_menu(cx, sub);
            if let Some((_, nested)) = self.nested.as_ref() {
                let mut rows = sub_node.children.clone();
                rows.push(self.one_menu(cx, nested));
                sub_node = sub_node.with_children(rows);
            }
            let mut rows = node.children.clone();
            rows.push(sub_node);
            node = node.with_children(rows);
        }
        Some(node.modal())
    }

    fn one_menu(&self, cx: &Shell, menu: &ContextMenu) -> SemanticNode {
        let enabled = self.enabled_items(menu);
        let items = menu.items();
        // Dividers, captions and stepper rows answer `false`: publishing them
        // would offer a client a control that does nothing.
        let selectable = items.iter().filter(|action| action.selectable()).count();
        let mut index = 0;
        let mut children: Vec<SemanticNode> = items
            .iter()
            .enumerate()
            .filter(|(_, action)| action.selectable())
            .map(|(i, action)| {
                let checked = action.checked();
                let mut node = SemanticNode::new(
                    cx.instance(MENU, menu.row_instance(i), ITEM),
                    if checked.is_some() {
                        Role::MenuItemCheckBox
                    } else {
                        Role::MenuItem
                    },
                )
                .with_label(action.label().to_string())
                .with_bounds(menu.item_rect(cx.viewport, i))
                .with_actions([Action::Click, Action::Focus])
                .disabled(!enabled.get(i).copied().unwrap_or(true))
                .with_position(index);
                if let Some(on) = checked {
                    node = node.with_toggled(on);
                }
                // The line above an external folder's removal, which says
                // its files stay, is no control: a reader hears it as what
                // the removal is described by.
                if *action == context_menu::MenuAction::DirectoryRemove {
                    node = node.with_description(
                        context_menu::MenuAction::DirectoryRemoveHint
                            .label()
                            .to_string(),
                    );
                }
                index += 1;
                node
            })
            .collect();
        // A row's buttons — a stepper's `−` and `+`, a card's Download, a
        // strip's logos — are controls of their own, each a button named by
        // what its tooltip says, placed where it is drawn. A readout is not
        // a control a client can act on, and is left out.
        for (i, action) in items.iter().enumerate() {
            for (c, control) in action.controls().iter().enumerate() {
                let live = match control {
                    koru_ui::Control::Button { enabled, .. } => *enabled,
                    koru_ui::Control::Segment { .. } => true,
                    koru_ui::Control::Toggle { .. } => true,
                    koru_ui::Control::Link { visible: true, .. } => true,
                    koru_ui::Control::Link { visible: false, .. } => continue,
                    koru_ui::Control::Readout(_) => continue,
                };
                let Some((label, _)) = context_menu::control_tooltip(*action, c) else {
                    continue;
                };
                let Some(bounds) = menu.control_rect(cx.viewport, i, c) else {
                    continue;
                };
                let mut node = SemanticNode::new(
                    cx.instance(MENU, menu.control_instance(i, c), ITEM),
                    if matches!(control, koru_ui::Control::Toggle { .. }) {
                        Role::CheckBox
                    } else {
                        Role::Button
                    },
                )
                .with_label(label)
                .with_bounds(bounds)
                .with_actions([Action::Click])
                .disabled(!live);
                if let koru_ui::Control::Toggle { on } = control {
                    node = node.with_toggled(*on);
                }
                children.push(node);
            }
        }
        SemanticNode::new(cx.instance(MENU, menu.instance, parts::ROOT), Role::Menu)
            .with_label(t(cx.lang, Key::A11yMenu))
            .with_bounds(menu.panel(cx.viewport))
            // `Role::Menu` is one of the roles AccessKit counts as a selection
            // container, which is what makes an item's total readable.
            .with_size_of_set(selectable)
            .with_children(children)
    }

    /// Which row of which live menu an id names.
    fn menu_row_at(&self, id: u64) -> Option<(Level, usize)> {
        self.live_menus().into_iter().find_map(|(level, menu)| {
            menu.and_then(|menu| menu.row_of_instance(id))
                .map(|index| (level, index))
        })
    }

    /// Which control of which row of which live menu an id names.
    fn menu_control_at(&self, id: u64) -> Option<(Level, usize, usize)> {
        self.live_menus().into_iter().find_map(|(level, menu)| {
            menu.and_then(|menu| menu.control_of_instance(id))
                .map(|(row, c)| (level, row, c))
        })
    }

    /// Press a menu control from a client, the way the pointer does: a live
    /// button runs its action and the menu stays up; a dimmed one refuses.
    fn press_menu_control(&mut self, level: Level, row: usize, c: usize) -> bool {
        let menu = match level {
            Level::Root => self.menu.as_ref(),
            Level::Sub => self.submenu.as_ref().map(|(_, menu)| menu),
            Level::Nested => self.nested.as_ref().map(|(_, menu)| menu),
        };
        let Some(menu) = menu else {
            return false;
        };
        let Some(action) = menu.items().get(row).copied() else {
            return false;
        };
        let live = action.controls().get(c).is_some_and(|control| {
            matches!(
                control,
                koru_ui::Control::Button { enabled: true, .. }
                    | koru_ui::Control::Segment { .. }
                    | koru_ui::Control::Toggle { .. }
                    | koru_ui::Control::Link { visible: true, .. }
            )
        });
        if !live {
            return false;
        }
        let Some(pressed) = context_menu::control_action(action, c) else {
            return false;
        };
        let subject = menu.subject.clone();
        self.run_menu_action(subject, pressed)
    }

    fn set_menu_hover(&mut self, level: Level, index: usize) {
        let slot = match level {
            Level::Root => self.menu.as_mut(),
            Level::Sub => self.submenu.as_mut().map(|(_, menu)| menu),
            Level::Nested => self.nested.as_mut().map(|(_, menu)| menu),
        };
        if let Some(menu) = slot {
            menu.hover = Some(index);
        }
    }

    /// Whether `id` is a live menu's *own* id rather than one of its rows'.
    fn names_a_live_menu(&self, id: u64) -> bool {
        self.live_menus()
            .into_iter()
            .any(|(_, menu)| menu.is_some_and(|menu| menu.instance == id))
    }
}

/// Which kind of surface is standing, as an untranslated keyword.
///
/// One table, read twice: it is the blocker node's own identity, and it is what
/// the shell's revision folds in — so the tree and the number that says the
/// tree changed cannot disagree about what is on top.
pub(super) fn blocker_keyword(blockers: Blockers) -> &'static str {
    match blockers {
        Blockers::None => parts::BLOCKER.name(),
        Blockers::Modal(kind) => modal_keyword(kind),
        Blockers::Prompt(kind) => prompt_keyword(kind),
    }
}

fn blocker_part(blockers: Blockers) -> ControlPart {
    ControlPart::new(blocker_keyword(blockers))
}

fn modal_keyword(kind: koru_workspace_host::routing::ModalKind) -> &'static str {
    use koru_workspace_host::routing::ModalKind as K;
    match kind {
        K::Error => "error",
        K::Import => "import",
        K::Updates => "updates",
        K::UpdateNewer => "update-newer",
        K::Confirm => "confirm",
        K::ReminderOverlay => "reminders",
        K::ReminderManagement => "reminder-management",
        K::Recording => "recording",
        K::NewBot => "new-bot",
        K::ContextMenu => "menu",
        K::PlaceChooser => "place-chooser",
        K::MediaViewer => "media-viewer",
        K::BotWork => "bot-work",
    }
}

fn prompt_keyword(kind: koru_workspace_host::routing::PromptKind) -> &'static str {
    use koru_workspace_host::routing::PromptKind as K;
    match kind {
        K::MoveTo => "move-to",
        K::Search => "search",
        K::NewDocument => "new-document",
        K::LinkDevice => "link-device",
        K::Appearance => "appearance",
        K::Rename => "rename",
        K::Snapshot => "snapshot",
        K::NewList => "new-list",
        K::ReminderCreation => "reminder-creation",
        K::Delegate => "delegate",
        K::FontPicker => "font-picker",
    }
}

/// Whether a request names something inside the standing blocker.
///
/// The other half of publishing the blocker alone: a client may still hold an
/// id from before the menu opened, and performing it would be the shell acting
/// on a control the keyboard cannot currently reach.
pub(super) fn is_blocker_target(view: &MainView, target: Occurrence) -> bool {
    if view.directory_name_target(target) {
        return true;
    }
    if view.directory_ui.modal() {
        return view.directory_modal_target(target);
    }
    if view.assignment_is_target(target)
        || view.routine_creation_is_target(target)
        || view.artifact_is_target(target)
    {
        return true;
    }
    if confirm_answer_of(view, target).is_some() || confirm_option(view, target).is_some() {
        return true;
    }
    if view.blockers() == Blockers::Modal(koru_workspace_host::routing::ModalKind::ContextMenu)
        && view.pin_menu_is_target(target)
    {
        return true;
    }
    if let Some(id) = instance_of(target, MENU) {
        return view.menu_row_at(id).is_some() || view.names_a_live_menu(id);
    }
    if super::place_chooser::is_target(view, target) {
        return true;
    }
    if view.blockers() == Blockers::Prompt(koru_workspace_host::routing::PromptKind::Search)
        && view.launcher_is_target(target)
    {
        return true;
    }
    // The New bot dialog's own controls, while it is what stands.
    if view.blockers() == Blockers::Modal(koru_workspace_host::routing::ModalKind::NewBot)
        && view.new_bot_is_target(target)
    {
        return true;
    }
    // The reminder popover's own controls, when it is what is standing. A menu
    // and the bell's overlay both sit above it in the table, so asking the
    // table rather than the surface is what stops a request reaching a panel
    // something else has covered.
    //
    // The hollow blocker node performs nothing, so naming it is not a reason to
    // reach past it either.
    if view.blockers() == Blockers::Modal(koru_workspace_host::routing::ModalKind::MediaViewer)
        && super::viewer::action_of(target).is_some()
    {
        return true;
    }
    if view.blockers() == Blockers::Modal(koru_workspace_host::routing::ModalKind::BotWork)
        && view.bot_work_is_target(target)
    {
        return true;
    }
    is_reminder_popover(view.blockers()) && super::reminders::is_popover_target(view, target)
}

/// **The answer a request names on the window's standing confirmation**, if
/// it names one of its buttons and the confirmation is what stands.
pub(super) fn confirm_answer_of(
    view: &MainView,
    target: Occurrence,
) -> Option<koru_ui::confirm::Outcome> {
    use koru_ui::confirm::Outcome;
    if view.blockers() != Blockers::Modal(koru_workspace_host::routing::ModalKind::Confirm)
        || view.confirm.is_none()
        || super::surface_of(target) != Some(SHELL)
    {
        return None;
    }
    [Outcome::Cancel, Outcome::Alternative, Outcome::Confirm]
        .into_iter()
        .find(|outcome| answer_part(*outcome) == Some(target.part))
}

/// Whether the standing blocker is the reminder popover — either of its two
/// modes, which are one surface and one owner.
fn is_reminder_popover(blockers: Blockers) -> bool {
    matches!(
        blockers,
        Blockers::Modal(koru_workspace_host::routing::ModalKind::ReminderManagement)
            | Blockers::Prompt(koru_workspace_host::routing::PromptKind::ReminderCreation)
    )
}

/// Route a request at an open menu, through the menu's own keys.
pub(super) fn action(view: &mut MainView, target: Occurrence, action: Action) -> bool {
    if view.pin_menu_action(target, action) {
        return true;
    }
    use winit::keyboard::{Key as WKey, NamedKey};

    let Some(id) = instance_of(target, MENU) else {
        return false;
    };
    if !matches!(action, Action::Click | Action::Focus) {
        return false;
    }
    if let Some((level, row, c)) = view.menu_control_at(id) {
        return action == Action::Click && view.press_menu_control(level, row, c);
    }
    let Some((level, index)) = view.menu_row_at(id) else {
        return false;
    };
    view.set_menu_hover(level, index);
    if action == Action::Focus {
        // The highlight *is* the menu's keyboard position, so moving it is the
        // whole of what a focus request means here.
        return true;
    }
    // Enter is the one key that chooses, at every level, and it is where the
    // enabled test, the popover-closing rule and `run_menu_action` already
    // live.
    view.menu_key(&WKey::Named(NamedKey::Enter))
}
