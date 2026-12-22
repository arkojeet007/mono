// SPDX-License-Identifier: MPL-2.0
use super::*;
use elements::{LIST, pitch};
use koru_core::schema::WorkspaceDoc;
use koru_draw::{
    ImageCache,
    el::{FrameCx, Interaction, Name},
    geometry::Rect,
};
use koru_workspace::Workspace;
use koru_workspace_host::{ImeTarget, ImeTargetId, View, accessibility::Revision};
use vello::{Scene, kurbo::Affine};
use winit::{
    event::{Ime, MouseScrollDelta},
    keyboard::{Key as Input, ModifiersState, NamedKey},
};

impl QueueView {
    fn review_words(&self) -> Option<(Uuid, Rect, Rect)> {
        if self.attached.is_some()
            || self.menu.is_some()
            || self.history.is_some()
            || self.seek.is_some()
            || self.advancing_frame.is_some()
            || self.problem.is_some()
        {
            return None;
        }
        let current = self.current.as_ref()?;
        let CardId::Result(_) = current.id() else {
            return None;
        };
        let frame = self.frame.as_ref()?;
        Some((
            current.card.item.occurrence,
            frame.rect_of(koru_ai_ui::ReviewBody::WORDS)?,
            frame.node(LIST)?.rect,
        ))
    }

    fn quote_recipient(&self) -> Option<&koru_ai_core::bots::Bot> {
        let address = self.current.as_ref()?.card.address;
        self.snapshot
            .as_ref()?
            .bots
            .iter()
            .find(|b| Some(b.id.as_uuid()) == address.bot)
    }

    fn quote_result(&mut self) -> bool {
        let Some((id, _, _)) = self.review_words() else {
            return false;
        };
        let Some(passage) = self.review_body.borrow().selected(id).map(str::to_owned) else {
            return false;
        };
        let Some(row) = self.quote_recipient() else {
            return false;
        };
        self.target = Some(Target::Quote(row.clone().into(), passage));
        self.review_body.borrow_mut().clear();
        true
    }
    pub(crate) fn can_compose_reply(&self) -> bool {
        self.floating
            && self.menu.is_none()
            && self.seek.is_none()
            && self.pending.is_none()
            && self.problem.is_none()
            && self
                .current
                .as_ref()
                .is_some_and(|c| !c.settled && matches!(c.id(), CardId::Result(_)))
            && self.inputs.len() == 1
    }

    pub(crate) fn take_reply_picker(&mut self) -> Option<koru_ai_ui::ComputerPickerKind> {
        let kind = self.path_request.take()?;
        if !self.can_compose_reply() {
            return None;
        }
        self.path_opening = Some(self.opening);
        Some(kind)
    }

    // A native file dialog may outlive a particular result. Only insert a
    // visible reference in the originating draft. No file is uploaded.
    pub(crate) fn insert_reply_path(&mut self, path: &std::path::Path) -> bool {
        if self.path_opening.take() != Some(self.opening)
            || !path.is_absolute()
            || !self.can_compose_reply()
            || self.recording.is_some()
        {
            return false;
        }
        let Some(path) = path.to_str().filter(|s| !s.contains(['\n', '\r'])) else {
            return false;
        };
        let mut input = self.inputs[0].borrow_mut();
        if !input.begin_composition(&mut self.engine) {
            return false;
        }
        input.commit_composition(&mut self.engine, &format!("\"{path}\" "));
        drop(input);
        self.input_changed(0);
        true
    }

    pub(crate) fn take_reply_voice(&mut self) -> bool {
        std::mem::take(&mut self.wants_voice) && self.can_compose_reply()
    }

    pub(crate) fn recording_reply(&self) -> bool {
        self.recording.is_some()
    }

    pub(crate) fn reply_mic_hit(&self, x: f32, y: f32) -> bool {
        self.recording.is_some() && self.hit(x, y) == Some(Action::Dictate)
    }

    pub(super) fn end_composition(&mut self) {
        self.wants_voice = false;
        if self.recording.take().is_some()
            && let Some(field) = self.inputs.first()
        {
            field.borrow_mut().cancel_composition(&mut self.engine);
        }
    }

    pub(crate) fn dictate_reply(&mut self, action: &koru_dictation::DictationAction) -> bool {
        use koru_dictation::DictationAction::*;
        let generation = action.generation();
        if matches!(action, Begin { .. }) {
            if self.recording.is_some()
                || !self.can_compose_reply()
                || !self.inputs[0]
                    .borrow_mut()
                    .begin_composition(&mut self.engine)
            {
                return false;
            }
            self.focus = Some(Action::Input(0));
            self.recording = self.id().map(|id| (generation, id));
            return true;
        }
        let Some((active, card)) = self.recording else {
            return false;
        };
        if active != generation {
            return false;
        }
        if self.id() != Some(card) || self.inputs.is_empty() {
            self.recording = None;
            return false;
        }
        match action {
            Update { text, .. } => self.inputs[0]
                .borrow_mut()
                .update_composition(&mut self.engine, text.as_str()),
            Commit { text, .. } => {
                self.recording = None;
                self.inputs[0]
                    .borrow_mut()
                    .commit_composition(&mut self.engine, text.as_str());
                self.input_changed(0);
            }
            Cancel { .. } => self.end_composition(),
            Begin { .. } => unreachable!(),
        }
        true
    }

    pub(super) fn key_for(&self, action: Action) -> Id {
        self.controls
            .iter()
            .find(|(_, a)| *a == action)
            .map(|(key, _)| *key)
            .unwrap_or_else(|| self.control_key(action))
    }
    pub(super) fn control_key(&self, action: Action) -> Id {
        let mut r = Revision::new();
        r.uuid(self.owner)
            .str(&format!("{}/{action:?}", self.opening));
        if matches!(action, Action::Conversation(_) | Action::MoreThreads) {
            r.u64(self.epoch);
        }
        Id::model(r.finish().into(), "waiting-control")
    }
    fn instance(&self, key: Id) -> u64 {
        let mut r = Revision::new();
        r.uuid(self.owner).str(&format!("{key:?}"));
        r.finish()
    }
    pub(crate) fn controls(&self) -> Vec<(u64, String, Rect, bool)> {
        let mut controls = vec![];
        if let Some(frame) = &self.frame {
            for n in &frame.nodes {
                if let (Some(key), Some(Name::Text(label))) = (n.key, &n.label) {
                    controls.push((self.instance(key), label.clone(), n.rect, n.focusable));
                }
            }
        }
        controls
    }
    fn field_index(&self, id: u64) -> Option<usize> {
        self.controls.iter().find_map(|(key, a)| match a {
            Action::Input(i) if self.instance(*key) == id => Some(*i),
            _ => None,
        })
    }
    pub(crate) fn field_value(&self, id: u64) -> Option<String> {
        let index = self.field_index(id)?;
        if self.current.is_none() {
            return Some(self.inputs.get(index)?.borrow().value());
        }
        let item = &self.current.as_ref()?.card.item;
        let secret = matches!(item.question.as_ref().map(|q|&q.prompt),Some(thread::Prompt::Questions{questions,..}) if questions.get(index)?.secret);
        Some(if secret {
            String::new()
        } else {
            self.inputs.get(index)?.borrow().value()
        })
    }
    pub(crate) fn set_value(&mut self, id: u64, text: &str) -> bool {
        let Some(i) = self.field_index(id) else {
            return false;
        };
        self.inputs[i].borrow_mut().set_text(&mut self.engine, text);
        self.input_changed(i);
        true
    }
    pub(crate) fn focused_id(&self) -> Option<u64> {
        self.controls
            .iter()
            .find(|(_, a)| Some(*a) == self.focus)
            .map(|(k, _)| self.instance(*k))
    }
    pub(crate) fn accessible_action(&mut self, id: u64, action: accesskit::Action) -> bool {
        let Some(&(key, a)) = self.controls.iter().find(|(k, _)| self.instance(*k) == id) else {
            return false;
        };
        match action {
            accesskit::Action::Click => self.activate(a),
            accesskit::Action::Focus => {
                self.move_focus(key, a);
                true
            }
            _ => false,
        }
    }
    pub(crate) fn revise(&self, r: &mut Revision) {
        r.uuid(self.owner).str(&format!(
            "{}/{}/{:?}/{}",
            self.opening, self.revision, self.focus, self.scroll
        ));
    }
    fn move_focus(&mut self, key: Id, a: Action) {
        self.review_body.borrow_mut().clear();
        self.focus = Some(a);
        if let Action::History(history::Move::Pick(koru_ui::date_grid::Control::Day(d))) = a
            && let Some(h) = &mut self.history
        {
            h.calendar = Some(d);
        }
        if let Some((_, offset)) = self.frame.as_ref().and_then(|f| f.reveal(key)) {
            self.scroll = offset.max(0.);
        }
    }
    fn hit(&self, x: f32, y: f32) -> Option<Action> {
        let key = self.frame.as_ref()?.hit_at(x, y)?;
        self.controls.iter().find(|c| c.0 == key).map(|c| c.1)
    }
    pub(super) fn capture_anchor(&mut self) {
        if self.current.is_some() || self.menu.is_some() {
            return;
        }
        let Some(frame) = &self.frame else { return };
        for &(key, action) in &self.controls {
            if let Action::View(id) = action
                && let Some(node) = frame.node(key)
                && node.rect.y + node.rect.h > 0.
            {
                self.anchor = Some((id, node.rect.y));
                return;
            }
        }
    }
    fn focused_field(&self) -> Option<(usize, Rect)> {
        let a @ Action::Input(i) = self.focus? else {
            return None;
        };
        let rect = self.frame.as_ref()?.node(self.key_for(a))?.rect;
        self.inputs.get(i)?;
        Some((i, rect))
    }
    fn step(&mut self, back: bool) -> bool {
        if self.controls.is_empty() {
            return false;
        }
        let n = self.controls.len();
        let index = self
            .controls
            .iter()
            .position(|(_, a)| Some(*a) == self.focus)
            .map_or(if back { n - 1 } else { 0 }, |i| {
                if back { (i + n - 1) % n } else { (i + 1) % n }
            });
        let (key, a) = self.controls[index];
        self.move_focus(key, a);
        true
    }
    fn menu_on(&mut self, action: Action) -> bool {
        match action {
            Action::Menu(_) | Action::More(_) => self.activate(action),
            Action::View(id @ CardId::Result(_)) => self.activate(Action::More(id)),
            _ => false,
        }
    }
    pub(super) fn layout(&mut self, l: Lang) -> (koru_draw::el::El, Frame) {
        let (tree, controls) = self.elements(l);
        self.controls = controls;
        let interaction = Interaction {
            hot: self.hot.map(|a| self.key_for(a)),
            pressed: None,
            focused: self.focus.map(|a| self.key_for(a)),
        };
        let (w, h) = self.viewport;
        let f = tree.layout(
            &mut self.engine,
            &mut self.cache,
            Rect::new(0., 0., w, h),
            FrameCx::root().with_interaction(interaction),
        );
        (tree, f)
    }
    pub(super) fn paint(&mut self, scene: &mut Scene, root: Affine, l: Lang) {
        if let (Some(tree), Some(frame)) = (&self.review_tree, &self.advancing_frame) {
            frame.paint(tree, scene, root, &mut self.engine);
            return;
        }
        let (mut tree, mut f) = self.layout(l);
        if self.menu == Some(Menu::Chips) && f.node(self.key_for(Action::Overflow)).is_none() {
            self.dismiss_menu();
            (tree, f) = self.layout(l);
        }
        // A returned history row, or the day reached with a month key,
        // may be outside a short viewport. Reveal once after navigation.
        if self.history.is_some()
            && self.frame.is_none()
            && let Some(a) = self.focus
            && let Some((_, offset)) = f.reveal(self.key_for(a))
        {
            self.scroll = offset;
            (tree, f) = self.layout(l);
        }
        if let Some((id, y)) = self.anchor
            && !self.reading
            && !self.dirty
        {
            self.anchor = None;
            let key = self.key_for(Action::View(id));
            if f.node(key).is_none()
                && let Some(i) = self
                    .rows
                    .as_ref()
                    .and_then(|rows| rows.rows.iter().position(|r| r.first.order.id == id))
            {
                self.scroll = pitch(self.quiet_inbox()) * i as f32;
                (tree, f) = self.layout(l);
            }
            if let Some(node) = f.node(key) {
                self.scroll = (self.scroll + node.rect.y - y).max(0.);
                (tree, f) = self.layout(l);
            }
        }
        f.paint(&tree, scene, root, &mut self.engine);
        if self.menu.is_none()
            && self.seek.is_none()
            && self.problem.is_none()
            && self
                .current
                .as_ref()
                .is_some_and(|c| matches!(c.id(), CardId::Result(_)))
            && self.quote_recipient().is_some()
            && let Some(rect) = f.rect_of(koru_ai_ui::ReviewBody::WORDS)
            && let Some(list) = f.node(LIST)
        {
            self.review_body.borrow_mut().paint_pill(
                scene,
                root,
                &mut self.engine,
                l,
                rect,
                list.rect,
            );
        }
        let now = Instant::now();
        if let Some((toast, _)) = &self.transition_toast
            && let Some(alpha) = toast.alpha(now)
            && self.menu.is_none()
        {
            let (width, height) = self.viewport;
            let over = Rect::new(0., 0., width, height);
            let floor = f
                .node(self.key_for(Action::Input(0)))
                .map_or(height, |input| input.rect.y.clamp(height * 0.5, height));
            toast.draw(scene, root, &mut self.engine, over, floor, alpha, now);
        }
        let calendar = self
            .history
            .as_ref()
            .filter(|h| h.calendar.is_some() && self.problem.is_none());
        if let Some(menu) = self.menu.or_else(|| calendar.map(|_| Menu::Calendar)) {
            let anchor = match menu {
                Menu::Calendar => Some(if calendar.is_some_and(|h| h.from_live) {
                    Action::ViewHistory
                } else {
                    Action::History(history::Move::Calendar)
                }),
                Menu::Context => Some(Action::AddContext),
                Menu::Row(id) => Some(Action::More(id)),
                Menu::RunDetails => Some(Action::RunDetails),
                Menu::Bot(bot) => Some(Action::Menu(bot)),
                Menu::Chips => Some(Action::Overflow),
                Menu::Confirm(_) => None,
            }
            .and_then(|a| f.node(self.key_for(a)))
            .map(|n| n.rect);
            let popup = self.paint_menu(scene, root, l, menu, anchor);
            if matches!(menu, Menu::Bot(_)) && self.current.is_some() {
                self.menu_underlay = Some(f);
            }
            f = popup;
        }
        // A partial refill can be shorter than the previous scroll offset.
        if !(self.directory.is_some() && (self.reading || self.dirty))
            && let Some((_, offset)) = f.node(LIST).and_then(|n| n.scroll)
        {
            self.scroll = offset;
        }
        self.review_tree = ((self.current.is_some()
            || (self.rows.is_some() && self.history.is_none()))
            && (self.menu.is_none() || self.menu_underlay.is_some())
            && self.problem.is_none())
        .then(|| Box::new(tree));
        self.frame = Some(f);
        // A resize or theme change can invalidate the retained list mid-read.
        if self.opening_from_list() && self.problem.is_none() && self.notice.is_none() {
            self.advancing_frame = self.frame.take();
            self.controls.clear();
        }
    }

    fn paint_clear_prompt(
        &mut self,
        scene: &mut Scene,
        root: Affine,
        l: Lang,
        clear: Clear,
    ) -> Frame {
        use koru_draw::el::{Length, Role, col, row};
        use koru_draw::theme::Space;
        use koru_i18n::fill;
        use koru_ui::{
            button::ActionStyle,
            prompt::{KoruPrompt, KoruPromptAction},
        };

        let count = number(l, clear.count);
        let (title, confirm) = if clear.pause.is_some() {
            (
                t(l, Key::BotsReviewClearAndPause).to_owned(),
                t(l, Key::QueueClearPause).to_owned(),
            )
        } else {
            (
                if clear.count == 1 {
                    t(l, Key::QueueClearTitleOne).to_owned()
                } else {
                    fill(t(l, Key::QueueClearTitle), &[&count])
                },
                fill(t(l, Key::BotsReviewClearConfirm), &[&count]),
            )
        };
        let routine = self
            .frozen
            .as_ref()
            .map(|(_, shares, _)| shares.as_slice())
            .unwrap_or(&self.catalog)
            .iter()
            .find(|r| Some(r.share.routine) == clear.routine && r.bot == clear.bot);
        let description = match (routine, clear.count) {
            (Some(r), 1) => fill(t(l, Key::QueueConfirmRoutineOne), &[&r.share.name]),
            (Some(r), _) => fill(t(l, Key::QueueConfirmRoutine), &[&count, &r.share.name]),
            (None, 1) => t(l, Key::QueueConfirmOne).to_owned(),
            (None, _) => fill(t(l, Key::QueueConfirm), &[&count]),
        };
        let prompt = KoruPrompt::new(
            title,
            vec![description.clone()],
            vec![
                KoruPromptAction {
                    action: Action::Confirm,
                    label: confirm,
                    style: ActionStyle::Destructive,
                },
                KoruPromptAction {
                    action: Action::Cancel,
                    label: t(l, Key::BotsDialogCancel).into(),
                    style: ActionStyle::Secondary,
                },
            ],
        );
        let option_label = t(l, Key::QueueRememberClear);
        let prompt = if clear.pause.is_none() {
            prompt.with_checkbox(
                Action::RememberClear,
                option_label.into(),
                self.remember_clear,
            )
        } else {
            prompt
        };
        let panel = prompt.panel(&mut self.engine, self.viewport);
        koru_ui::modal::draw(scene, root, self.viewport, |scene| {
            prompt.draw(
                scene,
                root,
                &mut self.engine,
                panel,
                self.hot.as_ref(),
                self.focus.as_ref(),
            );
        });

        // The prompt owns all visual geometry. Publish just its measured
        // targets to the queue's keyboard, pointer and accessibility handlers.
        let rects = prompt.action_rects(&mut self.engine, panel);
        let checkbox = prompt.checkbox_rect(&mut self.engine, panel);
        let mut targets = col("Clear prompt")
            .id(LIST)
            .semantics(Role::Group)
            .name_text(format!("{} {description}", prompt.title))
            .pad_top(Space::Px(
                checkbox.map_or(rects[0].y, |rect| rect.y) - panel.y,
            ));
        self.controls.clear();
        if let Some(rect) = checkbox {
            let key = self.key_for(Action::RememberClear);
            self.controls.push((key, Action::RememberClear));
            targets = targets.gap(Space::Px(rects[0].y - rect.y - rect.h)).child(
                row("Clear preference row")
                    .pad_start(Space::Px(rect.x - panel.x))
                    .child(
                        row("Remember clear preference")
                            .id(key)
                            .w(Length::Runtime(rect.w, "prompt checkbox width"))
                            .h(Length::Runtime(rect.h, "prompt checkbox height"))
                            .hit()
                            .focusable()
                            .semantics(Role::Button)
                            .selected(self.remember_clear)
                            .action(koru_draw::el::Action::Click)
                            .action(koru_draw::el::Action::Focus)
                            .name_text(option_label),
                    ),
            );
        }
        let mut answers = row("Clear prompt answers")
            .pad_start(Space::Px(rects[1].x - panel.x))
            .gap(Space::Px(rects[0].x - rects[1].x - rects[1].w));
        for (button, rect) in prompt.actions.iter().zip(rects).rev() {
            let key = self.key_for(button.action);
            self.controls.push((key, button.action));
            answers = answers.child(
                row("Prompt answer")
                    .id(key)
                    .w(Length::Runtime(rect.w, "prompt action width"))
                    .h(Length::Runtime(rect.h, "prompt action height"))
                    .hit()
                    .focusable()
                    .semantics(Role::Button)
                    .action(koru_draw::el::Action::Click)
                    .action(koru_draw::el::Action::Focus)
                    .name_text(button.label.clone()),
            );
        }
        targets
            .child(answers)
            .layout(&mut self.engine, &mut self.cache, panel, FrameCx::root())
    }

    fn paint_menu(
        &mut self,
        scene: &mut Scene,
        root: Affine,
        l: Lang,
        menu: Menu,
        anchor: Option<Rect>,
    ) -> Frame {
        if let Menu::Confirm(clear) = menu {
            return self.paint_clear_prompt(scene, root, l, clear);
        }
        let (vw, vh) = self.viewport;
        use koru_draw::theme::{Profile, Space};
        let edge = if matches!(menu, Menu::Bot(_)) {
            Space::S4
        } else {
            Space::S2
        };
        let inset = edge.px(Profile::Desktop).min(vw * 0.1).min(vh * 0.1);
        let width = (vw - 2. * inset).min(match menu {
            Menu::Calendar => 288.,
            Menu::Context => 184.,
            Menu::Row(_) => 218.,
            Menu::Bot(_) => 248.,
            _ => 256.,
        });
        let (tree, controls) = self.popup_elements(l, menu, width);
        self.controls = controls;
        let cx = FrameCx::root().with_interaction(Interaction {
            hot: self.hot.map(|a| self.key_for(a)),
            pressed: None,
            focused: self.focus.map(|a| self.key_for(a)),
        });
        let limit = vh - 2. * inset;
        let size = tree.layout(
            &mut self.engine,
            &mut self.cache,
            Rect::new(0., 0., width, limit),
            cx,
        );
        let height = size
            .rect_of("Waiting actions")
            .map_or(limit, |r| (r.h + 12.).min(limit));
        let (x, y) = if let Some((x, y)) = self.menu_pointer {
            let left = x - width - 4.;
            let right = x + 4.;
            let flip = if l.is_rtl() {
                left >= inset
            } else {
                right + width > vw - inset
            };
            let above = y - height - 4.;
            let below = y + 4.;
            (
                if flip { left } else { right },
                if below + height > vh - inset && above >= inset {
                    above
                } else {
                    below
                },
            )
        } else if let Some(a) = anchor {
            let below = a.y + a.h + 4.;
            let above = a.y - height - 4.;
            let y = if below + height <= vh - inset || above < inset {
                below
            } else {
                above
            };
            let leading = matches!(
                menu,
                Menu::Calendar | Menu::Bot(_) | Menu::Context | Menu::RunDetails
            );
            (
                if leading != l.is_rtl() {
                    a.x
                } else {
                    a.x + a.w - width
                },
                y,
            )
        } else {
            ((vw - width) * 0.5, (vh - height) * 0.5)
        };
        let x = x.max(inset).min(vw - inset - width);
        let y = y.max(inset).min(vh - inset - height);
        let frame = tree.layout(
            &mut self.engine,
            &mut self.cache,
            Rect::new(x, y, width, height),
            cx,
        );
        let _panel = koru_draw::scene::floating_panel_scope(
            scene,
            root,
            x,
            y,
            width,
            height,
            &koru_draw::scene::Panel::popover(10.),
        );
        frame.paint(&tree, scene, root, &mut self.engine);
        frame
    }
}

impl View for QueueView {
    fn key(
        &mut self,
        _: &mut WorkspaceDoc,
        key: &Input,
        text: Option<&str>,
        mods: ModifiersState,
    ) -> bool {
        if let Some((id, _, _)) = self.review_words() {
            let chord = |shortcut| {
                koru_keys::registry::get(shortcut)
                    .chord
                    .matches(key, text, mods)
            };
            if chord(koru_keys::ShortcutId::AddSelectionToChat) && self.quote_result() {
                return true;
            }
            if chord(koru_keys::ShortcutId::Copy)
                && let Some(text) = self.review_body.borrow().selected(id)
            {
                koru_ui::clipboard::put_plain(text);
                return true;
            }
            if matches!(key, Input::Named(NamedKey::Escape))
                && self.review_body.borrow_mut().clear()
            {
                return true;
            }
        }
        if let Some(Action::Input(i)) = self.focus
            && i < self.inputs.len()
            && (self.current.is_none() || self.focused_field().is_some())
        {
            let handled = self.inputs[i]
                .borrow_mut()
                .key(&mut self.engine, key, text, mods);
            if matches!(handled, koru_ui::text_field::Typed::Handled) {
                self.input_changed(i);
                return true;
            }
        }
        if let Some(h) = &self.history {
            if matches!(key, Input::Named(NamedKey::Escape)) {
                return self.navigate(history::Move::Back);
            }
            if let Input::Named(
                n @ (NamedKey::ArrowLeft
                | NamedKey::ArrowRight
                | NamedKey::ArrowUp
                | NamedKey::ArrowDown
                | NamedKey::PageUp
                | NamedKey::PageDown),
            ) = key
                && h.calendar.is_some()
            {
                if let Some(day) = h
                    .grid(&self.zone)
                    .and_then(|g| g.navigation(*n, crate::format::lang().is_rtl()))
                {
                    self.calendar_focus(day);
                }
                return true;
            }
        }
        match key {
            Input::Named(NamedKey::Tab | NamedKey::ArrowDown | NamedKey::ArrowUp) => {
                self.step(mods.shift_key() || matches!(key, Input::Named(NamedKey::ArrowUp)))
            }
            Input::Named(NamedKey::Escape) if self.menu.is_some() => self.activate(Action::Cancel),
            Input::Named(NamedKey::Escape)
                if self.current.is_some() || self.filter.is_some() || self.opening_from_list() =>
            {
                self.activate(Action::Back)
            }
            Input::Named(NamedKey::Escape) => {
                self.target = Some(Target::Return);
                true
            }
            Input::Named(NamedKey::ContextMenu) => self.focus.is_some_and(|a| self.menu_on(a)),
            Input::Named(NamedKey::Enter | NamedKey::Space) => self
                .focus
                .is_some_and(|a| self.controls.iter().any(|c| c.1 == a) && self.activate(a)),
            Input::Named(NamedKey::Home) => {
                self.scroll = 0.;
                true
            }
            Input::Named(NamedKey::End) => {
                self.scroll = f32::MAX;
                true
            }
            Input::Named(NamedKey::PageUp | NamedKey::PageDown) => {
                self.scroll = (self.scroll
                    + if matches!(key, Input::Named(NamedKey::PageUp)) {
                        -self.viewport.1
                    } else {
                        self.viewport.1
                    })
                .max(0.);
                true
            }
            _ => false,
        }
    }
    fn ime_target(&self) -> Option<ImeTarget> {
        let (i, rect) = self.focused_field()?;
        Some(ImeTarget {
            id: ImeTargetId {
                owner: self.owner.as_u128() as u64,
                control: self.focused_id()?,
            },
            cursor_area: self.inputs[i].borrow().ime_cursor_area(rect),
        })
    }
    fn ime(&mut self, _: &mut WorkspaceDoc, target: ImeTargetId, event: &Ime) -> bool {
        if self.ime_target().is_none_or(|t| t.id != target) {
            return false;
        }
        let Some((i, _)) = self.focused_field() else {
            return false;
        };
        let changed = self.inputs[i].borrow_mut().ime(&mut self.engine, event);
        if changed {
            self.input_changed(i);
        }
        changed
    }
    fn context_menu(&mut self, _: &mut WorkspaceDoc, x: f32, y: f32) -> bool {
        if self.menu.is_some() {
            return self.activate(Action::Cancel);
        }
        let hit = self.hit(x, y).or_else(|| {
            let rect = self.frame.as_ref()?.rect_of("Routine review header")?;
            let bot = self.current.as_ref()?.card.address.bot?;
            rect.contains(x, y).then_some(Action::Menu(bot))
        });
        let opened = hit.is_some_and(|a| self.menu_on(a));
        if opened && self.menu.is_some() {
            self.menu_pointer = Some((x, y));
        }
        opened
    }
    fn mouse_down(&mut self, _: &mut WorkspaceDoc, x: f32, y: f32, _: bool) -> bool {
        if self.review_words().is_some() && self.review_body.borrow().pill_at(x, y) {
            return self.quote_result();
        }
        if let Some(g) = self.frame.as_ref().and_then(|f| f.scrollbar(LIST))
            && g.on_thumb(x, y)
        {
            self.drag = Some(y - g.thumb_top);
            return true;
        }
        if let Some((_, rect, clip)) = self.review_words()
            && clip.contains(x, y)
            && self.review_body.borrow_mut().press(rect, x, y, false)
        {
            self.focus = None;
            return true;
        }
        let cleared = self.review_body.borrow_mut().clear();
        let Some(a) = self.hit(x, y) else {
            if self.history.as_ref().is_some_and(|h| h.calendar.is_some()) {
                if self
                    .frame
                    .as_ref()
                    .and_then(|f| f.node(LIST))
                    .is_some_and(|n| n.rect.contains(x, y))
                {
                    return true;
                }
                return self.navigate(history::Move::Back);
            }
            if self.menu.is_some() {
                if self
                    .frame
                    .as_ref()
                    .and_then(|f| f.node(LIST))
                    .is_some_and(|n| n.rect.contains(x, y))
                {
                    return true;
                }
                return self.activate(Action::Cancel);
            }
            return cleared;
        };
        self.focus = Some(a);
        if let Some((i, rect)) = self.focused_field() {
            self.inputs[i]
                .borrow_mut()
                .click(&mut self.engine, rect, x, y);
            return true;
        }
        self.activate(a)
    }
    fn mouse_move(&mut self, x: f32, y: f32) -> bool {
        if let Some((_, rect, _)) = self.review_words()
            && self.review_body.borrow_mut().drag(rect, x, y)
        {
            return true;
        }
        if let Some(grab) = self.drag
            && let Some(v) = self
                .frame
                .as_ref()
                .and_then(|f| f.drag_offset(LIST, y, grab))
        {
            self.scroll = v;
            return true;
        }
        if let Some((i, rect)) = self.focused_field()
            && self.inputs[i].borrow_mut().drag(&mut self.engine, rect, x)
        {
            return true;
        }
        let hot = self.hit(x, y);
        let changed = hot != self.hot;
        self.hot = hot;
        changed
    }
    fn mouse_up(&mut self, _: &mut WorkspaceDoc) -> bool {
        for field in &self.inputs {
            field.borrow_mut().release();
        }
        self.drag.take().is_some() | self.review_body.borrow_mut().release()
    }
    fn mouse_double_click(&mut self, _: &WorkspaceDoc, x: f32, y: f32) -> bool {
        self.review_words().is_some_and(|(_, rect, clip)| {
            clip.contains(x, y) && self.review_body.borrow_mut().press(rect, x, y, true)
        })
    }
    fn scroll_by(&mut self, d: MouseScrollDelta) {
        let dy = match d {
            MouseScrollDelta::LineDelta(_, y) => {
                y * koru_draw::theme::role::ui().metrics.line_height * 3.
            }
            MouseScrollDelta::PixelDelta(p) => p.y as f32,
        };
        self.scroll = (self.scroll - dy).max(0.);
        if !self.reading && !self.dirty && self.current.is_none() && self.menu.is_none() {
            if self.more
                && dy < 0.
                && self.rows.as_ref().is_some_and(|r| {
                    self.scroll + self.viewport.1 >= pitch(self.quiet_inbox()) * r.rows.len() as f32
                })
            {
                self.activate(Action::MoreRows);
            } else if self.first > 0 && dy > 0. && self.scroll < pitch(self.quiet_inbox()) {
                self.activate(Action::Earlier);
            }
        }
    }
    fn set_viewport(&mut self, w: f32, h: f32) {
        if self.viewport != (w, h) {
            self.review_tree = None;
            self.advancing_frame = None;
            self.menu_underlay = None;
        }
        self.viewport = (w, h);
    }
    fn adopt(&mut self, _: &WorkspaceDoc) {}
    fn reseat(&mut self, _: &WorkspaceDoc) {
        self.invalidate_read();
    }
    fn invalidate(&mut self) {
        self.review_tree = None;
        self.cache.clear();
        self.review_body = RefCell::default();
        self.reset_controls();
    }
    fn maintenance_deadline(&self) -> Option<Instant> {
        let due = self.deadline?;
        Some(
            self.transition_toast
                .as_ref()
                .map_or(due, |(_, frame)| due.min(*frame)),
        )
    }
    fn maintain(&mut self, _: &mut WorkspaceDoc, now: Instant) -> bool {
        self.tick(now)
    }
    fn draw(
        &mut self,
        scene: &mut Scene,
        _: &Workspace,
        _: &ImageCache,
        root: Affine,
        _: bool,
        _: (f32, f32),
    ) {
        self.paint(scene, root, crate::format::lang());
    }
}
