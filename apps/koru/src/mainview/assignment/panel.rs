// SPDX-License-Identifier: MPL-2.0

//! The same ordered rows drive keyboard focus, scroll, hit testing and paint.

use super::*;
mod accessibility;
mod layout;
use koru_draw::{face::Face, scene};
use koru_ui::{
    button::{ActionButton, ActionStyle},
    text_input::InputStyle,
};
use layout::Layout;
use vello::{Scene, kurbo::Affine};
use winit::keyboard::{Key as Input, ModifiersState, NamedKey};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Page {
    Bots,
    Compose,
    Context,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Choose(usize),
    Address(usize),
    RemoveBot(usize),
    Go(Page),
    New,
    Input,
    Remove(usize),
    RemoveFile(usize),
    Context(usize),
    Files,
    Close,
    Cancel,
    Submit,
    Retry,
}

struct Row {
    text: String,
    action: Option<Action>,
    face: Option<u8>,
    heading: Option<&'static str>,
    error: bool,
}

impl Row {
    fn button(text: impl Into<String>, action: Action) -> Self {
        Self {
            text: text.into(),
            action: Some(action),
            face: None,
            heading: None,
            error: false,
        }
    }

    fn hint(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            action: None,
            face: None,
            heading: None,
            error: false,
        }
    }
}

impl Composer {
    pub(super) fn cursor(&self, x: f32, y: f32) -> winit::window::CursorIcon {
        match self.hits.iter().find(|(_, r)| r.contains(x, y)) {
            Some((Action::Input, _)) if self.page == Page::Compose && self.job.is_none() => {
                winit::window::CursorIcon::Text
            }
            Some(_) => koru_ui::cursor::PRESS,
            None => koru_ui::cursor::IDLE,
        }
    }

    pub(super) fn show_bots(&mut self, bots: &[Bot]) {
        self.page(Page::Bots);
        self.focus = bots
            .iter()
            .position(|bot| !self.draft.includes(bot.id))
            .map(Action::Choose)
            .unwrap_or(if self.draft.bots.is_empty() {
                Action::Cancel
            } else {
                Action::Go(Page::Compose)
            });
    }

    pub(super) fn page(&mut self, page: Page) {
        self.page = page;
        self.focus = match page {
            Page::Compose => Action::Input,
            Page::Bots => Action::Choose(0),
            Page::Context => Action::Files,
        };
        self.offset = 0;
        self.thumb = None;
        self.hits.clear();
    }

    fn rows(&self, owner: &Assignments, lang: koru_i18n::Lang) -> Vec<Row> {
        let label = |key| t(lang, key);
        let mut rows = Vec::new();
        let back = if !self.draft.bots.is_empty() {
            Action::Go(Page::Compose)
        } else {
            Action::Cancel
        };
        match self.page {
            Page::Bots => {
                let heading = label(if self.draft.bots.is_empty() {
                    Key::AssignPickerTitle
                } else {
                    Key::RoomPaneAdd
                });
                rows.push(Row {
                    heading: Some(heading),
                    ..Row::hint(heading)
                });
                if owner.listing.is_some() {
                    rows.push(Row::hint(label(Key::AssignLoading)))
                } else if let Some(error) = owner.error {
                    rows.push(Row::button(label(error), Action::Retry));
                } else if owner.bots.is_empty() {
                    rows.push(Row::hint(label(Key::AssignCreateHint)));
                } else if owner.bots.iter().all(|bot| self.draft.includes(bot.id)) {
                    rows.push(Row::hint(label(Key::RoomPaneNoBots)));
                }
                for (i, b) in owner.bots.iter().enumerate() {
                    if self.draft.includes(b.id) {
                        continue;
                    }
                    let mut row = Row::button(&b.name, Action::Choose(i));
                    row.face = Some(b.avatar);
                    rows.push(row);
                }
                rows.push(Row::button(label(Key::BotsNewBot), Action::New));
                if !self.draft.bots.is_empty() {
                    rows.push(Row::button(label(Key::Back), back));
                }
            }
            Page::Context => {
                rows.push(Row::button(label(Key::Back), back));
                rows.push(Row::button(label(Key::AssignAddFiles), Action::Files));
                for (i, page) in self.pages.iter().enumerate() {
                    let active = self
                        .draft
                        .context
                        .iter()
                        .any(|p| p.document_id == page.document_id);
                    rows.push(Row::button(
                        if active {
                            format!("✓ {}", page.title)
                        } else {
                            page.title.clone()
                        },
                        Action::Context(i),
                    ));
                }
            }
            Page::Compose => {
                let count = self.draft.bots.len();
                let shared = count > 1;
                rows.push(Row::hint(
                    label(Key::AssignToBot).trim_end_matches('@').trim(),
                ));
                rows.push(Row::button(label(Key::DelegateClose), Action::Close));
                for (index, bot) in self.draft.bots.iter().enumerate() {
                    let mut row = if shared {
                        let order = self
                            .draft
                            .mentions
                            .iter()
                            .position(|id| *id == bot.id)
                            .map(|i| format!("{} · ", i + 1))
                            .unwrap_or_default();
                        let lead = if index == 0 {
                            format!("{} · ", label(Key::RoomPaneLead))
                        } else {
                            String::new()
                        };
                        Row::button(
                            format!("{order}{lead}@{}", bot.name),
                            Action::Address(index),
                        )
                    } else {
                        Row::hint(&bot.name)
                    };
                    row.face = Some(bot.avatar);
                    rows.push(row);
                    rows.push(Row::button(
                        koru_i18n::fill(label(Key::AssignRoomRemove), &[&bot.name]),
                        Action::RemoveBot(index),
                    ));
                }
                if count < work::MAX_BOTS {
                    rows.push(Row::button(
                        format!("+ {}", label(Key::RoomPaneAdd)),
                        Action::Go(Page::Bots),
                    ));
                }
                if shared {
                    rows.push(Row::hint(label(Key::AssignRoomRouting)));
                } else {
                    rows.push(Row::hint(format!(
                        "“{}”",
                        self.draft
                            .entity
                            .excerpt_snapshot
                            .replace(['\r', '\n'], " ")
                    )));
                }
                rows.push(Row::button(label(Key::AssignHint), Action::Input));
                if !self.draft.context.is_empty() || !self.draft.files.is_empty() {
                    rows.push(Row::hint(label(Key::AssignAttached)));
                }
                for (i, page) in self.draft.context.iter().enumerate() {
                    rows.push(Row::button(page.title.clone(), Action::Remove(i)));
                }
                for (i, file) in self.draft.files.iter().enumerate() {
                    rows.push(Row::button(file.name.clone(), Action::RemoveFile(i)));
                }
                rows.push(Row::button(
                    label(Key::AiComposerAddContext),
                    Action::Go(Page::Context),
                ));
                if let Some(error) = self.error {
                    rows.push(Row {
                        error: true,
                        ..Row::hint(label(error))
                    });
                } else if shared {
                    rows.push(Row::hint(koru_i18n::fill(
                        label(Key::AssignRoomShared),
                        &[&count.to_string()],
                    )));
                } else {
                    rows.push(Row::hint(label(Key::AssignFootnote)));
                }
                rows.push(Row::button(label(Key::DelegateCancel), Action::Cancel));
                rows.push(Row::button(
                    label(if self.job.is_some() {
                        Key::AssignLoading
                    } else if shared {
                        Key::AssignRoomStart
                    } else {
                        Key::AssignAction
                    }),
                    Action::Submit,
                ));
            }
        }
        rows
    }
}

const PAD: f32 = theme::Space::S3.px(theme::Profile::Desktop);
const ROW: f32 = ActionButton::H + theme::Space::S1_5.px(theme::Profile::Desktop);
const GAP: f32 = theme::Space::S1.px(theme::Profile::Desktop);
impl Assignments {
    /// MainView has already converted wheel input to a positive distance for down.
    pub(in super::super) fn scroll(&mut self, delta: f32, pointer: (f32, f32)) -> bool {
        if let Some(m) = self.modal.as_mut()
            && delta != 0.
        {
            if m.hits.iter().any(|(action, r)| {
                *action == Action::Input
                    && r.contains(pointer.0, pointer.1)
                    && m.input.overflows(*r)
            }) && m.input.scroll_by(delta)
            {
                return true;
            }
            m.offset = m
                .offset
                .saturating_add_signed(if delta > 0. { 1 } else { -1 });
        }
        true
    }
    fn step(&mut self, view: Rect, backward: bool) {
        let Some(m) = self.modal.as_ref() else { return };
        let rows = m.rows(self, crate::format::lang());
        let Some(m) = self.modal.as_mut() else { return };
        let start = rows
            .iter()
            .position(|r| r.action == Some(m.focus))
            .unwrap_or(0);
        for n in 1..=rows.len() {
            let i = (start + if backward { rows.len() - n } else { n }) % rows.len();
            if let Some(action) = rows[i].action {
                m.focus = action;
                m.offset = Layout::new(m, (view.w, view.h), false, &rows).reveal(i);
                break;
            }
        }
    }
}

impl MainView {
    pub(in super::super) fn assignment_cursor(&self) -> winit::window::CursorIcon {
        self.assignments
            .modal
            .as_ref()
            .map_or(koru_ui::cursor::IDLE, |m| {
                m.cursor(self.pointer.0, self.pointer.1)
            })
    }

    pub(in super::super) fn assignment_ime_target(&self) -> Option<koru_workspace_host::ImeTarget> {
        let m = self.assignments.modal.as_ref()?;
        if m.page != Page::Compose || m.focus != Action::Input || m.job.is_some() {
            return None;
        }
        let (owner, control) = m.draft.id.as_u64_pair();
        Some(koru_workspace_host::ImeTarget {
            id: koru_workspace_host::ImeTargetId { owner, control },
            cursor_area: m.input.composition_rect().or_else(|| {
                m.hits
                    .iter()
                    .find(|(a, _)| *a == Action::Input)
                    .map(|(_, r)| *r)
            }),
        })
    }

    pub(in super::super) fn assignment_ime(&mut self, event: &winit::event::Ime) -> bool {
        use winit::event::Ime;
        let Some(m) = self.assignments.modal.as_mut() else {
            return false;
        };
        match event {
            Ime::Enabled => {}
            Ime::Preedit(text, _) if !text.is_empty() => {
                if !m.input.is_composing() {
                    m.input.begin_composition(&mut self.engine);
                }
                m.input.update_composition(&mut self.engine, text)
            }
            Ime::Commit(text) => m.input.commit_composition(&mut self.engine, text),
            Ime::Disabled | Ime::Preedit(..) => m.input.cancel_composition(&mut self.engine),
        }
        true
    }

    pub(in super::super) fn assignment_drag(&mut self, x: f32, y: f32) -> bool {
        if let Some(m) = self.assignments.modal.as_ref()
            && let Some(grab) = m.thumb
        {
            let lang = crate::format::lang();
            let layout = Layout::new(
                m,
                self.viewport,
                lang.is_rtl(),
                &m.rows(&self.assignments, lang),
            );
            self.assignments.modal.as_mut().unwrap().offset = layout.drag(y, grab);
            return true;
        }
        let Some(m) = self.assignments.modal.as_mut() else {
            return false;
        };
        if let Some((parent, row)) = m.parent_menu
            && parent.contains(x, y)
            && !row.contains(x, y)
            && !m.bounds.is_some_and(|b| b.contains(x, y))
        {
            self.assignments.modal = None;
            let pane = self.focused_view_rect();
            if let Some(leaf) = self.active_editing_leaf() {
                leaf.mouse_move(x - pane.x, y - pane.y);
            }
            return true;
        }
        if m.page == Page::Bots
            && let Some((action, _)) = m.hits.iter().find(|(_, r)| r.contains(x, y))
        {
            m.focus = *action;
        }
        if let Some((_, r)) = m.hits.iter().find(|(a, _)| *a == Action::Input) {
            if !m.input.scrollbar_drag(*r, y) {
                m.input.drag(&mut self.engine, *r, x, y);
            }
        }
        true
    }

    pub(in super::super) fn assignment_release(&mut self) -> bool {
        if let Some(m) = self.assignments.modal.as_mut() {
            m.thumb = None;
            m.input.release()
        }
        true
    }

    pub(in super::super) fn assignment_key(
        &mut self,
        key: &Input,
        text: Option<&str>,
        mods: ModifiersState,
    ) -> bool {
        let Some(m) = self.assignments.modal.as_mut() else {
            return false;
        };
        if m.job.is_some() {
            if matches!(key, Input::Named(NamedKey::Escape)) {
                self.assignment_action(Action::Cancel);
            }
            return true;
        }
        let action = match key {
            Input::Named(NamedKey::ArrowLeft) if m.parent_menu.is_some() => {
                self.assignments.modal = None;
                if let Some(leaf) = self.active_editing_leaf() {
                    leaf.view_mut().pointer = (-1., -1.);
                }
                return true;
            }
            Input::Named(NamedKey::Escape)
                if !m.draft.bots.is_empty() && m.page != Page::Compose =>
            {
                Action::Go(Page::Compose)
            }
            Input::Named(NamedKey::Escape) => Action::Cancel,
            Input::Named(NamedKey::Enter)
                if (mods.control_key() || mods.super_key()) && m.page == Page::Compose =>
            {
                Action::Submit
            }
            Input::Named(NamedKey::Enter | NamedKey::Space) if m.focus != Action::Input => m.focus,
            Input::Named(NamedKey::ArrowUp | NamedKey::ArrowDown) if m.focus == Action::Input => {
                m.input.key(&mut self.engine, key, text, mods);
                return true;
            }
            Input::Named(NamedKey::Tab | NamedKey::ArrowUp | NamedKey::ArrowDown) => {
                let back = matches!(key, Input::Named(NamedKey::ArrowUp)) || mods.shift_key();
                self.assignments
                    .step(Rect::new(0., 0., self.viewport.0, self.viewport.1), back);
                return true;
            }
            _ => {
                if m.page == Page::Compose {
                    m.focus = Action::Input;
                    m.input.key(&mut self.engine, key, text, mods);
                }
                return true;
            }
        };
        self.assignment_action(action);
        true
    }

    pub(in super::super) fn assignment_click(&mut self, x: f32, y: f32) -> bool {
        if let Some(m) = self.assignments.modal.as_ref()
            && m.page != Page::Compose
        {
            let lang = crate::format::lang();
            let layout = Layout::new(
                m,
                self.viewport,
                lang.is_rtl(),
                &m.rows(&self.assignments, lang),
            );
            if let Some(bar) = layout.scrollbar().filter(|b| b.in_gutter(x, y)) {
                let grab = bar.grab_at(x, y);
                let m = self.assignments.modal.as_mut().unwrap();
                m.thumb = Some(grab);
                m.offset = layout.drag(y, grab);
                return true;
            }
        }
        let Some(m) = self.assignments.modal.as_mut() else {
            return false;
        };
        if let Some(&(action, rect)) = m.hits.iter().find(|(_, r)| r.contains(x, y)) {
            if m.job.is_some() && !matches!(action, Action::Cancel | Action::Close) {
                return true;
            }
            if action == Action::Input {
                if !m.input.scrollbar_press(rect, x, y) {
                    m.input.click(&mut self.engine, rect, x, y);
                }
            }
            self.assignment_action(action);
        } else if m.parent_menu.is_some_and(|(_, row)| row.contains(x, y)) {
            return true;
        } else if m.bounds.is_some_and(|r| !r.contains(x, y)) {
            self.assignment_action(Action::Cancel);
        }
        true
    }

    pub(in super::super) fn draw_assignment(&mut self, canvas: &mut Scene, root: Affine) {
        let Some(m) = self.assignments.modal.as_ref() else {
            return;
        };
        let rows = m.rows(&self.assignments, crate::format::lang());
        let Some(m) = self.assignments.modal.as_mut() else {
            return;
        };
        let rtl = crate::format::lang().is_rtl();
        let layout = Layout::new(m, self.viewport, rtl, &rows);
        let Rect {
            x,
            y,
            w: width,
            h: height,
        } = layout.bounds;
        m.bounds = Some(layout.bounds);
        m.hits.clear();
        m.offset = layout.first;
        if m.page == Page::Bots {
            layout.draw_picker(canvas, root, &mut self.engine, &rows, m);
            if let Some(bar) = layout.scrollbar() {
                koru_ui::scrollbar::draw(
                    canvas,
                    root,
                    bar,
                    m.thumb.is_some() || bar.in_gutter(self.pointer.0, self.pointer.1),
                );
            }
            return;
        }
        let _panel = scene::floating_panel_scope(
            canvas,
            root,
            x,
            y,
            width,
            height,
            &scene::Panel::popover(PAD),
        );
        let p = theme::p();
        let _column = koru_draw::inspect::scope(
            "Assignment composer",
            "column",
            root,
            scene::rect(x, y, width, height),
            |record| {
                record.property("padding", PAD, "Space::S3");
                record.property("gap", GAP, "Space::S1");
            },
        );
        if m.page != Page::Compose
            && let Some(bar) = layout.scrollbar()
        {
            koru_ui::scrollbar::draw(
                canvas,
                root,
                bar,
                m.thumb.is_some() || bar.in_gutter(self.pointer.0, self.pointer.1),
            );
        }
        for (i, row) in rows.iter().enumerate() {
            let Some(mut rect) = layout.row(i) else {
                continue;
            };
            let _row = koru_draw::inspect::scope(
                "Assignment control",
                "row",
                root,
                scene::rect(rect.x, rect.y, rect.w, rect.h),
                |_| {},
            );
            let hot = rect.contains(self.pointer.0, self.pointer.1);
            let focused = row.action == Some(m.focus);
            if let Some(action) = row.action {
                m.hits.push((action, rect));
            }
            let engine = &mut self.engine;
            let center = rect.y + rect.h / 2.;
            let inset = |r: &mut Rect, amount: f32| {
                if !rtl {
                    r.x += amount;
                }
                r.w = (r.w - amount).max(1.);
            };
            let place = |r: Rect, size: f32| if rtl { r.x + r.w - size } else { r.x };
            let draw_text = |canvas: &mut Scene,
                             engine: &mut koru_draw::text::TextEngine,
                             r: Rect,
                             text: &str,
                             style: theme::TextStyle,
                             y: f32,
                             ink| {
                let label = engine.elided(text, style, r.w.max(1.));
                let layout = engine.simple_layout(&label, style);
                scene::draw_layout(
                    canvas,
                    root,
                    &layout,
                    place(r, layout.width()),
                    y - layout.height() / 2.,
                    Some(ink),
                );
            };
            if m.page == Page::Context {
                if hot || focused {
                    scene::fill(
                        canvas,
                        root,
                        p.hover_tint,
                        &scene::rrect(rect.x, rect.y, rect.w, rect.h, 2. * GAP),
                    );
                }
                rect.x += 2. * GAP;
                rect.w -= 4. * GAP;
                if matches!(row.action, Some(Action::Files | Action::Go(Page::Compose))) {
                    let icon = match row.action {
                        Some(Action::Files) => koru_draw::icons::PAPERCLIP,
                        _ if rtl => koru_draw::icons::ARROW_RIGHT,
                        _ => koru_draw::icons::ARROW_LEFT,
                    };
                    let mark = engine.icon_layout(icon, 16.);
                    scene::draw_layout(
                        canvas,
                        root,
                        &mark,
                        place(rect, mark.width()),
                        center - mark.height() / 2.,
                        Some(p.text_dim),
                    );
                    inset(&mut rect, 24.);
                }
                draw_text(
                    canvas,
                    engine,
                    rect,
                    &row.text,
                    theme::role::row(),
                    center,
                    p.text,
                );
                continue;
            }
            if row.face.is_some() {
                let remove = layout.row(i + 1).unwrap();
                let full = rect.union(remove);
                let selected = matches!(row.action,Some(Action::Address(n)) if m.draft.mentions.contains(&m.draft.bots[n].id));
                let shape =
                    scene::rrect(full.x, full.y + 2., full.w, full.h - 4., (full.h - 4.) / 2.);
                scene::fill(
                    canvas,
                    root,
                    if selected { p.row_selected } else { p.chip_bg },
                    &shape,
                );
                scene::stroke(
                    canvas,
                    root,
                    if focused || selected {
                        p.focus_ring
                    } else {
                        p.panel_border
                    },
                    theme::BORDER_W,
                    &shape,
                );
                inset(&mut rect, GAP);
                let d = 18.;
                Face::new(row.face.unwrap(), &row.text).draw(
                    canvas,
                    root,
                    engine,
                    Rect::new(place(rect, d), center - d / 2., d, d),
                );
                inset(&mut rect, d + GAP);
                draw_text(
                    canvas,
                    engine,
                    rect,
                    &row.text,
                    theme::role::row(),
                    center,
                    p.text,
                );
                continue;
            }
            match row.action {
                Some(Action::Input) => m.input.draw_in(
                    canvas,
                    root,
                    engine,
                    rect,
                    Some(&row.text),
                    focused,
                    InputStyle::form(focused),
                ),
                Some(Action::Remove(_) | Action::RemoveFile(_) | Action::Go(_)) => {
                    let add = matches!(row.action, Some(Action::Go(_)));
                    let icon = match row.action {
                        Some(Action::Remove(_)) => koru_draw::icons::DOCUMENT,
                        Some(Action::RemoveFile(_)) => koru_draw::icons::PAPERCLIP,
                        _ => koru_draw::icons::PLUS,
                    };
                    let shape =
                        scene::rrect(rect.x, rect.y + 2., rect.w, rect.h - 4., (rect.h - 4.) / 2.);
                    if !add {
                        scene::fill(canvas, root, p.chip_bg, &shape);
                    }
                    if hot {
                        scene::fill(canvas, root, p.hover_tint, &shape);
                    }
                    scene::stroke(
                        canvas,
                        root,
                        if focused {
                            p.focus_ring
                        } else {
                            p.panel_border
                        },
                        theme::BORDER_W,
                        &shape,
                    );
                    rect.x += 2. * GAP;
                    rect.w -= 4. * GAP;
                    let glyph = engine.icon_layout(icon, 14.);
                    scene::draw_layout(
                        canvas,
                        root,
                        &glyph,
                        place(rect, glyph.width()),
                        center - glyph.height() / 2.,
                        Some(p.text_dim),
                    );
                    inset(&mut rect, 18.);
                    if !add {
                        let cross = engine.simple_layout("×", theme::role::row());
                        scene::draw_layout(
                            canvas,
                            root,
                            &cross,
                            if rtl {
                                rect.x
                            } else {
                                rect.x + rect.w - cross.width()
                            },
                            center - cross.height() / 2.,
                            Some(p.text_dim),
                        );
                        if rtl {
                            rect.x += 14.;
                        }
                        rect.w -= 14.;
                    }
                    draw_text(
                        canvas,
                        engine,
                        rect,
                        row.text.trim_start_matches("+ "),
                        theme::role::row(),
                        center,
                        if add { p.text_dim } else { p.text },
                    );
                }
                Some(action) => {
                    let style = match action {
                        Action::Submit => ActionStyle::Primary,
                        Action::Cancel => ActionStyle::Secondary,
                        _ => ActionStyle::Ghost,
                    };
                    let close = matches!(action, Action::Close | Action::RemoveBot(_));
                    let arrow = (action == Action::Submit).then_some(koru_draw::icons::ARROW_UP);
                    let label = engine.elided(
                        if close { "×" } else { &row.text },
                        theme::role::row(),
                        (rect.w
                            - if close {
                                GAP
                            } else if arrow.is_some() {
                                40.
                            } else {
                                2. * PAD
                            })
                        .max(1.),
                    );
                    ActionButton::new(&label, style, arrow)
                        .draw_focused(canvas, root, engine, rect, hot, focused);
                }
                None => {
                    if i == rows.len() - 3 {
                        scene::fill(
                            canvas,
                            root,
                            p.panel_border,
                            &scene::rect(
                                rect.x.min(x + PAD),
                                rect.y - GAP * 0.5,
                                width - 2. * PAD,
                                1.,
                            ),
                        );
                    }
                    let excerpt = rows
                        .get(i + 1)
                        .is_some_and(|next| next.action == Some(Action::Input))
                        && m.draft.bots.len() == 1;
                    if excerpt {
                        scene::fill(
                            canvas,
                            root,
                            p.chip_bg,
                            &scene::rrect(rect.x, rect.y, rect.w, rect.h, 2. * GAP),
                        );
                        inset(&mut rect, PAD);
                        rect.w -= GAP;
                    }
                    draw_text(
                        canvas,
                        engine,
                        rect,
                        &row.text,
                        theme::role::meta(),
                        center,
                        if row.error {
                            p.close_hover
                        } else if excerpt {
                            p.text
                        } else {
                            p.text_dim
                        },
                    );
                }
            }
        }
    }
}
