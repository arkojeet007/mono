// SPDX-License-Identifier: MPL-2.0

//! Optional review step for a confirmation. The exclusive choice and the
//! checklist have separate indices so a choice can never grant an option.
use super::*;
mod picker;
use crate::dropdown::Dropdown;

pub(super) struct Review {
    picker: Option<picker::Picker>,
    details: Vec<(String, String)>,
    heading: String,
    choices: Vec<(String, String)>,
    selected: usize,
    expanded: bool,
    disclosure: String,
    summary: String,
    notice: String,
    disabled_choice_action: Option<String>,
}

const ROW: f32 = 48.;
const CHOICE: f32 = 62.;
const GAP: f32 = 12.;

impl Review {
    fn detail_height(&self, index: usize) -> f32 {
        if self
            .picker
            .as_ref()
            .is_some_and(|p| p.detail == index && p.has_dropdown())
        {
            ROW + GAP
        } else {
            ROW
        }
    }
    fn details_height(&self) -> f32 {
        (0..self.details.len()).map(|i| self.detail_height(i)).sum()
    }
}

impl Confirm {
    /// Show read-only details, one required choice and an optional checklist.
    /// All display strings are supplied by the caller.
    pub fn with_review(
        mut self,
        details: Vec<(String, String)>,
        heading: &str,
        choices: Vec<(String, String)>,
        selected: usize,
        disclosure: &str,
        summary: &str,
    ) -> Self {
        assert!(selected < choices.len());
        self.review = Some(Box::new(Review {
            picker: None,
            details,
            heading: heading.into(),
            choices,
            selected,
            expanded: false,
            disclosure: disclosure.into(),
            summary: summary.into(),
            notice: String::new(),
            disabled_choice_action: None,
        }));
        self
    }

    /// Show an inline action (such as "Upgrade Pod") inside a disabled review
    /// choice card while another choice remains selectable. Activating it
    /// yields [`Outcome::Alternative`].
    pub fn with_disabled_choice_action(mut self, label: impl Into<String>) -> Self {
        if let Some(r) = &mut self.review {
            let label = label.into();
            if !label.trim().is_empty() {
                r.disabled_choice_action = Some(label);
            }
        }
        self
    }

    pub(super) fn has_disabled_choice_action(&self) -> bool {
        let Some(r) = &self.review else {
            return false;
        };
        r.disabled_choice_action.is_some()
            && self.picker_page().is_none()
            && (0..r.choices.len()).any(|i| self.review_enabled(i))
            && (0..r.choices.len()).any(|i| !self.review_enabled(i))
    }

    fn disabled_choice_action_index(&self) -> Option<usize> {
        if !self.has_disabled_choice_action() {
            return None;
        }
        let r = self.review.as_ref()?;
        (0..r.choices.len()).find(|&i| !self.review_enabled(i))
    }

    pub(super) fn review_action_rect(
        &self,
        engine: &mut TextEngine,
        viewport: (f32, f32),
    ) -> Option<(&str, Rect)> {
        let idx = self.disabled_choice_action_index()?;
        let r = self.review.as_ref()?;
        let label = r.disabled_choice_action.as_deref()?;
        let body = self.body_rect(engine, viewport);
        let card = self.review_controls(body).get(idx)?.2;
        let text_w = engine.simple_layout(label, theme::role::meta()).width();
        let w = (text_w + 14.0).min((card.w - 24.0).max(1.0));
        let h = 22.0;
        Some((
            label,
            Rect::new(card.x + card.w - 8.0 - w, card.y + 9.0, w, h),
        ))
    }

    /// Bounding rect of the inline action on a disabled review choice, if shown.
    pub fn disabled_choice_action_rect(
        &self,
        engine: &mut TextEngine,
        viewport: (f32, f32),
    ) -> Option<Rect> {
        self.review_action_rect(engine, viewport)
            .map(|(_, rect)| rect)
    }

    pub fn review_choice(&self) -> Option<usize> {
        self.review.as_ref().map(|r| r.selected)
    }
    /// The consequences of confirming, immediately above the action row.
    pub fn with_review_notice(mut self, notice: String) -> Self {
        if let Some(r) = &mut self.review {
            r.notice = notice;
        }
        self
    }

    /// Append an additional notice line above the action row without replacing
    /// any existing review notice.
    pub fn append_review_notice(mut self, extra: &str) -> Self {
        if let Some(r) = &mut self.review
            && !extra.trim().is_empty()
        {
            if !r.notice.is_empty() {
                r.notice.push('\n');
            }
            r.notice.push_str(extra);
        }
        self
    }

    pub(super) fn notice(&self) -> Option<&str> {
        self.review
            .as_ref()
            .map(|r| r.notice.as_str())
            .filter(|s| !s.is_empty())
    }
    /// A display value may arrive after the question, without resetting consent.
    pub fn update_detail(&mut self, index: usize, value: String) {
        if let Some((_, display)) = self.review.as_mut().and_then(|r| r.details.get_mut(index)) {
            *display = value;
        }
    }
    pub fn review_expanded(&self) -> bool {
        self.review.as_ref().is_some_and(|r| r.expanded)
    }
    pub fn is_choice(&self, i: usize) -> bool {
        if let Some(p) = self
            .review
            .as_ref()
            .and_then(|r| r.picker.as_ref())
            .filter(|p| p.open)
        {
            return p.rows().get(i).is_some_and(|(_, on)| on.is_some());
        }
        self.review.as_ref().is_some_and(|r| i < r.choices.len())
    }

    pub fn description(&self) -> std::borrow::Cow<'_, str> {
        let Some(r) = &self.review else {
            return (&self.body[..]).into();
        };
        let mut description = self.body.clone();
        for (label, value) in &r.details {
            description.push_str(&format!("\n{label}  {value}"));
        }
        description.push_str(&format!("\n{}  {}", r.heading, r.choices[r.selected].0));
        if let Some(notice) = self.notice() {
            description.push('\n');
            description.push_str(notice);
        }
        description.into()
    }

    pub(super) fn visible_options(&self) -> Option<&Options> {
        self.options
            .as_deref()
            .filter(|_| self.review.is_none() || self.review_expanded())
    }

    pub(super) fn review_count(&self) -> usize {
        self.review.as_ref().map_or(0, |r| {
            r.choices.len()
                + usize::from(self.options.is_some())
                + usize::from(r.picker.as_ref().is_some_and(picker::Picker::has_dropdown))
        })
    }

    pub(super) fn checklist_index(&self, i: usize) -> Option<usize> {
        i.checked_sub(self.review_count())
    }

    pub(super) fn activate_review(&mut self, i: usize) {
        if self
            .review
            .as_ref()
            .and_then(|r| r.picker.as_ref())
            .is_some_and(picker::Picker::has_dropdown)
            && i + 1 == self.review_count()
        {
            self.activate_picker(None);
            return;
        }
        if !self.review_enabled(i) {
            return;
        }
        let Some(r) = &mut self.review else { return };
        if i < r.choices.len() {
            r.selected = i;
        } else {
            r.expanded = !r.expanded;
        }
        self.focus = Hit::Option(i);
        self.focus_moved = true;
        self.hover = None;
    }

    pub(super) fn review_height(&self) -> f32 {
        self.review.as_ref().map_or(0., |r| {
            GAP + r.details_height()
                + 34.
                + CHOICE
                + if self.options.is_some() {
                    GAP + button::H
                } else {
                    0.
                }
        })
    }

    pub(super) fn review_controls(&self, body: Rect) -> Vec<(&str, Option<bool>, Rect)> {
        let Some(r) = &self.review else { return vec![] };
        let y = body.y + body.h + GAP + r.details_height() + 34.;
        let w = (body.w + 8.) / r.choices.len() as f32;
        let mut result: Vec<_> = r
            .choices
            .iter()
            .enumerate()
            .map(|(i, (name, _))| {
                (
                    name.as_str(),
                    Some(i == r.selected),
                    Rect::new(body.x + i as f32 * w, y, w - 8., CHOICE),
                )
            })
            .collect();
        if self.options.is_some() {
            result.push((
                &r.disclosure,
                None,
                Rect::new(body.x, y + CHOICE + GAP, body.w, button::H),
            ));
        }
        if let Some(p) = r.picker.as_ref().filter(|p| p.has_dropdown()) {
            result.push((&r.details[p.detail].1, None, p.field(body)));
        }
        result
    }

    pub(super) fn draw_review(
        &self,
        canvas: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        viewport: (f32, f32),
    ) {
        let Some(r) = &self.review else { return };
        let body = self.body_rect(engine, viewport);
        let p = theme::p();
        if let Some(notice) = self.notice() {
            let note = engine.simple_layout_wrapped(notice, theme::role::meta(), body.w);
            let panel = self.panel(engine, viewport);
            let y = panel.y + panel.h - PAD - button::H - 18. - note.height();
            scene::draw_layout(canvas, root, &note, body.x, y, Some(p.text_dim));
        }
        let line = |canvas: &mut Scene,
                    engine: &mut TextEngine,
                    label: &str,
                    x: f32,
                    y: f32,
                    w: f32,
                    meta: bool| {
            let style = if meta {
                theme::role::meta()
            } else {
                body_style()
            };
            let label = engine.elided(label, style, w.max(1.)).to_owned();
            let text = engine.simple_layout(&label, style);
            scene::draw_layout_first_line(
                canvas,
                root,
                &text,
                x,
                y - text.height() * 0.5,
                Some(if meta { p.text_dim } else { p.text }),
            );
        };
        let mut y = body.y + body.h + GAP;
        let h = r.details_height();
        if h > 0. {
            scene::stroke(
                canvas,
                root,
                p.panel_border,
                theme::BORDER_W,
                &scene::rrect(body.x, y, body.w, h, 9.),
            );
        }
        for (i, (label, value)) in r.details.iter().enumerate() {
            if i > 0 {
                scene::fill(
                    canvas,
                    root,
                    p.panel_border,
                    &scene::rect(body.x + 12., y, body.w - 24., theme::BORDER_W as f32),
                );
            }
            line(
                canvas,
                engine,
                label,
                body.x + 12.,
                y + 14.,
                body.w - 24.,
                true,
            );
            if let Some(picker) = r
                .picker
                .as_ref()
                .filter(|p| p.detail == i && p.has_dropdown())
            {
                let idx = self.review_count() - 1;
                Dropdown::new(value).open(picker.open).draw_focused(
                    canvas,
                    root,
                    engine,
                    picker.field(body),
                    self.hover == Some(Hit::Option(idx)),
                    self.focused_option() == Some(idx),
                    1.,
                );
            } else {
                line(
                    canvas,
                    engine,
                    value,
                    body.x + 12.,
                    y + 32.,
                    body.w - 24.,
                    false,
                );
            }
            y += r.detail_height(i);
        }
        line(canvas, engine, &r.heading, body.x, y + 18., body.w, false);
        let disabled_action_idx = self.disabled_choice_action_index();
        let disabled_action = self
            .review_action_rect(engine, viewport)
            .map(|(label, rect)| (label.to_owned(), rect));
        for (i, (label, on, rect)) in self.review_controls(body).into_iter().enumerate() {
            if i >= r.choices.len() + usize::from(self.options.is_some()) {
                continue;
            }
            let shape = scene::rrect(rect.x, rect.y, rect.w, rect.h, 8.);
            let enabled = self.review_enabled(i);
            let selected = enabled && on == Some(true);
            if selected || (enabled && self.hover == Some(Hit::Option(i))) {
                scene::fill(
                    canvas,
                    root,
                    if selected {
                        p.accent.multiply_alpha(0.08)
                    } else {
                        p.hover_tint
                    },
                    &shape,
                );
            } else if !enabled && on.is_some() {
                scene::fill(canvas, root, p.panel_border.multiply_alpha(0.14), &shape);
            }
            scene::stroke(
                canvas,
                root,
                if selected { p.accent } else { p.panel_border },
                theme::BORDER_W,
                &shape,
            );
            if self.focused_option() == Some(i) {
                button::focus_stroke(canvas, root, p, rect, 8., 1.);
            }
            if on.is_some() {
                let inline_action = disabled_action_idx
                    .filter(|&idx| idx == i)
                    .and(disabled_action.as_ref());
                let title_w = match inline_action {
                    Some((_, action_rect)) => (action_rect.x - (rect.x + 12.) - 6.).max(1.),
                    None => rect.w - 46.,
                };
                line(
                    canvas,
                    engine,
                    label,
                    rect.x + 12.,
                    rect.y + 20.,
                    title_w,
                    !enabled,
                );
                line(
                    canvas,
                    engine,
                    &r.choices[i].1,
                    rect.x + 12.,
                    rect.y + 42.,
                    rect.w - 24.,
                    true,
                );
                if let Some((action_label, action_rect)) = inline_action {
                    let hovered = self.hover == Some(Hit::ReviewAction);
                    let focused = self.focus == Hit::ReviewAction && self.focus_moved;
                    let pill = scene::rrect(
                        action_rect.x,
                        action_rect.y,
                        action_rect.w,
                        action_rect.h,
                        6.,
                    );
                    scene::fill(
                        canvas,
                        root,
                        p.accent.multiply_alpha(if hovered { 0.16 } else { 0.08 }),
                        &pill,
                    );
                    if focused {
                        button::focus_stroke(canvas, root, p, *action_rect, 6., 1.);
                    }
                    let text = engine.simple_layout(action_label, theme::role::meta());
                    scene::draw_layout_first_line(
                        canvas,
                        root,
                        &text,
                        action_rect.x + (action_rect.w - text.width()) * 0.5,
                        action_rect.y + (action_rect.h - text.height()) * 0.5,
                        Some(p.accent),
                    );
                } else {
                    let at = ((rect.x + rect.w - 20.) as f64, (rect.y + 20.) as f64);
                    scene::stroke(
                        canvas,
                        root,
                        if selected {
                            p.accent
                        } else if enabled {
                            p.checkbox
                        } else {
                            p.panel_border
                        },
                        theme::BORDER_W,
                        &vello::kurbo::Circle::new(at, 7.),
                    );
                    if selected {
                        scene::fill(canvas, root, p.accent, &vello::kurbo::Circle::new(at, 4.));
                    }
                }
            } else {
                let count = self.selected_options().count();
                let summary = if count == 0 {
                    r.summary.clone()
                } else {
                    count.to_string()
                };
                let mid = rect.y + rect.h / 2.;
                line(
                    canvas,
                    engine,
                    label,
                    rect.x + 12.,
                    mid,
                    rect.w * 0.55,
                    false,
                );
                line(
                    canvas,
                    engine,
                    &summary,
                    rect.x + rect.w * 0.61,
                    mid,
                    rect.w * 0.39 - 32.,
                    true,
                );
                let x = rect.x + rect.w - 16.;
                let dy = if r.expanded { -2. } else { 2. };
                for dx in [-4., 4.] {
                    scene::stroke(
                        canvas,
                        root,
                        p.text_dim,
                        1.5,
                        &vello::kurbo::Line::new(
                            ((x + dx) as f64, (mid - dy) as f64),
                            (x as f64, (mid + dy) as f64),
                        ),
                    );
                }
            }
        }
    }
}
