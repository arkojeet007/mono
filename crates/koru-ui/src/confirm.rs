// SPDX-License-Identifier: MPL-2.0

//! A modal question with two answers, one of which destroys something --
//! or, when the question genuinely has three, with a second answer beside
//! them (see [`Confirm::with_alternative`]).
//!
//! Generic rather than trash-specific on purpose: `ErrorDialog` and
//! `CloseDialog` are already two copies of one recipe, and a third would make it
//! hard to argue against a fourth. It carries strings; the **owner** holds what
//! the question is about and matches on the answer.
//!
//! ### Enter executes the declared default
//!
//! `ErrorDialog` says Enter runs the primary — the button in the corner. Here
//! the corner button destroys twenty-four documents. A modal that appears under
//! somebody's hands and reads the next Enter as *yes, bin all of that* is
//! precisely the accident it was put up to prevent, so **this dialog's declared
//! default is Cancel** — the safe, non-destructive answer in
//! [ADR-265](../../../docs/decisions/ADR-251-275.md)'s table — and the
//! destructive one is reached by Tab or by the pointer. That is what this type
//! exists for rather than a third `ErrorDialog`, and it is unchanged.
//!
//! What ADR-265 adds is that the default is now **declared rather than
//! implied**, so a confirmation that should be acceptable by Enter can say so
//! instead of the rule being global:
//!
//! - [`Confirm::with_default`] — a *reversible* action the person explicitly
//!   invoked. Archiving and soft-deleting a workspace are the first, in
//!   `koru-workspaces-ui`.
//! - [`Confirm::declaring_no_default`] — irreversible or high-impact, where
//!   Enter must answer nothing at all until a button is deliberately focused.
//!
//! **A deliberately focused button always wins.** Tab moves the focus, and from
//! then on Enter activates what is focused rather than what was declared —
//! which is the last row of the DESIGN table and the reason the declaration
//! cannot make the visible focus ring lie.

use koru_draw::geometry::Rect;
use koru_draw::text::TextEngine;
use koru_draw::{scene, theme};
use vello::Scene;
use vello::kurbo::Affine;
use winit::keyboard::{Key, NamedKey};
use winit::window::CursorIcon;

use crate::button::{self, ButtonRole};
mod review;
use review::Review;

const WIDTH: f32 = 420.0;
const PAD: f32 = 20.0;
const RADIUS: f32 = 10.0;
/// Between the warning mark and the title beside it.
const MARK_GAP: f32 = 8.0;
const EDGE: f32 = 16.0;

fn title_style() -> theme::TextStyle {
    theme::role::section_heading()
}
fn body_style() -> theme::TextStyle {
    theme::role::row()
}

/// How far the warning mark moves a title in `style` along its line.
pub fn warning_inset(style: theme::TextStyle) -> f32 {
    style.metrics.line_height + MARK_GAP
}

/// **The mark a warning's title begins with**: an exclamation in a tinted
/// disc, on the title's first line and as tall as it. `(x, y)` is where that
/// line starts; the title follows [`warning_inset`] further on.
pub fn draw_warning_mark(
    scene: &mut Scene,
    root: Affine,
    engine: &mut TextEngine,
    (x, y): (f32, f32),
    style: theme::TextStyle,
) {
    let p = theme::p();
    let side = style.metrics.line_height;
    scene::fill(
        scene,
        root,
        p.close_hover.multiply_alpha(0.18),
        &vello::kurbo::Circle::new(
            ((x + side * 0.5) as f64, (y + side * 0.5) as f64),
            (side * 0.5) as f64,
        ),
    );
    let bang = engine.simple_layout("!", style);
    scene::draw_layout_first_line(
        scene,
        root,
        &bang,
        x + (side - bang.width()) * 0.5,
        y + (side - bang.height()) * 0.5,
        Some(p.close_hover),
    );
}

/// What the dialog wants done.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum Outcome {
    /// Still open. A press missed, or a key moved the focus.
    Keep,
    Cancel,
    /// The destructive answer. The owner knows what it is about.
    Confirm,
    /// **The second answer**, for a question that has one — see
    /// [`Confirm::with_alternative`]. Never produced by a dialog that
    /// declared none, so a caller that did not ask for it can leave the arm
    /// with the others that change nothing.
    Alternative,
}

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
enum Hit {
    Option(usize),
    Cancel,
    Alternative,
    Confirm,
}

pub struct Confirm {
    signin_lang: Option<koru_i18n::Lang>,
    chosen_method: Option<button::SignInMethod>,
    review: Option<Box<Review>>,
    options: Option<Box<Options>>,
    title: String,
    body: String,
    /// The answering button's label. Always the right-hand one.
    confirm_label: String,
    /// What the answering button *is*. Destructive by default, because that is
    /// what this type was written for; see [`Confirm::with_role`] for the one
    /// other question that belongs here.
    confirm_role: ButtonRole,
    /// Whether the badge says *something is about to go*.
    badge: bool,
    /// The second answer's label, for a question that has three. `None` is
    /// every other question, and then nothing about this type changes.
    alternative_label: Option<String>,
    cancel_label: String,
    /// **Cancel, on arrival.** See the module docs.
    focus: Hit,
    /// Whether the focus above was *moved there* rather than merely started
    /// there. Enter follows a deliberately focused button and the declared
    /// default otherwise, and those are only the same answer by coincidence.
    focus_moved: bool,
    /// **What Enter does before anything is focused** (ADR-265). `Some(Cancel)`
    /// unless a caller says otherwise: this dialog's answer destroys something,
    /// and the safe answer is the one an in-flight keystroke may reach.
    default_action: Option<Outcome>,
    hover: Option<Hit>,
}

struct Options {
    page_size: usize,
    heading: String,
    actions: Vec<String>,
    disabled: Vec<usize>,
    start: usize,
    rows: Vec<(String, bool)>,
}

impl Options {
    fn visible(&self) -> usize {
        if self.actions.len() == 2 {
            self.rows.len()
        } else {
            (self.rows.len() - self.start).min(self.page_size)
        }
    }
}

impl Confirm {
    /// A short checklist for an explicit decision. Selection is local to the
    /// dialog until its owner accepts. All rows start unchecked.
    pub fn with_options(
        mut self,
        heading: &str,
        all: &str,
        none: &str,
        labels: Vec<String>,
    ) -> Self {
        if !labels.is_empty() {
            self.options = Some(Box::new(Options {
                page_size: Self::PAGE,
                heading: heading.into(),
                actions: vec![all.into(), none.into()],
                disabled: vec![],
                start: 0,
                rows: labels.into_iter().map(|label| (label, false)).collect(),
            }));
        }
        self
    }

    pub fn selected_options(&self) -> impl Iterator<Item = usize> + '_ {
        self.options.iter().flat_map(|o| {
            o.rows
                .iter()
                .enumerate()
                .filter_map(|(i, (_, on))| on.then_some(i))
        })
    }

    pub fn focused_option(&self) -> Option<usize> {
        match self.focus {
            Hit::Option(i) if self.focus_moved => Some(i),
            _ => None,
        }
    }

    /// Paginate a checklist and mark rows which are shown for information only.
    pub fn with_option_status(mut self, disabled: Vec<usize>, previous: &str, next: &str) -> Self {
        if let Some(o) = self.options.as_mut() {
            o.disabled = disabled;
            if self.review.is_some() {
                o.page_size = 3;
            }
            if o.rows.len() > o.page_size && o.actions.len() == 2 {
                o.actions.extend([previous.to_owned(), next.to_owned()]);
            }
        }
        self
    }

    const PAGE: usize = 5;

    pub fn option_page(&self) -> usize {
        self.options.as_ref().map_or(0, |o| o.start / o.page_size)
    }

    pub fn option_enabled(&self, i: usize) -> bool {
        if self.signin_lang.is_some() {
            return i < button::SignInMethod::ALL.len();
        }
        if self.picker_page().is_some() {
            return self.review_enabled(i);
        }
        let Some(i) = self.checklist_index(i) else {
            return self.review_enabled(i);
        };
        let Some(o) = self.visible_options() else {
            return false;
        };
        if i < 2 {
            return o.rows.len() > 0 && (0..o.rows.len()).any(|n| !o.disabled.contains(&n));
        }
        if i < o.actions.len() {
            return if i == 2 {
                o.start > 0
            } else {
                o.start + o.page_size < o.rows.len()
            };
        }
        let n = o.start + (i - o.actions.len());
        n < o.rows.len()
            && (o.actions.len() == 2 || n < o.start + o.page_size)
            && !o.disabled.contains(&n)
    }

    pub fn activate_option(&mut self, i: usize) -> bool {
        if self.signin_lang.is_some() {
            self.chosen_method = button::SignInMethod::ALL.get(i).copied();
            return self.chosen_method.is_some();
        }
        if !self.option_enabled(i) {
            return false;
        }
        if self.picker_page().is_some() {
            self.activate_picker(Some(i));
            return true;
        }
        let control = i;
        let Some(i) = self.checklist_index(i) else {
            self.activate_review(i);
            return true;
        };
        let Some(o) = self.options.as_mut() else {
            return false;
        };
        if i < 2 {
            for (n, (_, on)) in o.rows.iter_mut().enumerate() {
                *on = i == 0 && !o.disabled.contains(&n);
            }
        } else if i < o.actions.len() {
            if i == 2 {
                o.start -= o.page_size
            } else {
                o.start += o.page_size
            }
        } else if let Some((_, on)) = o.rows.get_mut(o.start + i - o.actions.len()) {
            *on = !*on;
        } else {
            return false;
        }
        self.focus = Hit::Option(control);
        self.focus_moved = true;
        true
    }

    /// All, None and the rows, in keyboard order. A state marks a checkbox.
    pub fn option_controls(
        &self,
        engine: &mut TextEngine,
        viewport: (f32, f32),
    ) -> Vec<(&str, Option<bool>, Rect)> {
        if let Some(lang) = self.signin_lang {
            let body = self.body_rect(engine, viewport);
            let area = Rect::new(body.x, body.y + body.h + 12.0, body.w, 0.0);
            let rects = button::SignInMethod::rects(engine, lang, area, false);
            return button::SignInMethod::ALL
                .into_iter()
                .zip(rects)
                .map(|(method, rect)| (method.label(lang), None, rect))
                .collect();
        }
        if self.review.is_none() && self.options.is_none() {
            return vec![];
        }
        let body = self.body_rect(engine, viewport);
        if let Some(rows) = self.picker_controls(body, viewport) {
            return rows;
        }
        let mut controls = self.review_controls(body);
        let Some(o) = self.visible_options() else {
            return controls;
        };
        let y = body.y + body.h + self.review_height() + 12.0;
        let mut end = body.x + body.w;
        for label in o.actions.iter().rev() {
            let w = engine.simple_layout(label, body_style()).width() + 16.0;
            end -= w;
            controls.push((label.as_str(), None, Rect::new(end, y, w, button::H)));
        }
        controls[self.review_count()..].reverse();
        for (i, (label, on)) in o.rows.iter().skip(o.start).take(o.visible()).enumerate() {
            controls.push((
                label.as_str(),
                Some(*on),
                Rect::new(body.x, y + (i + 1) as f32 * button::H, body.w, button::H),
            ));
        }
        controls
    }

    pub fn new(
        title: impl Into<String>,
        body: impl Into<String>,
        confirm_label: impl Into<String>,
    ) -> Self {
        Self::localized(title, body, confirm_label, "Cancel")
    }

    /// Construct the shared confirmation with both actions localized by the
    /// owning product surface.
    pub fn localized(
        title: impl Into<String>,
        body: impl Into<String>,
        confirm_label: impl Into<String>,
        cancel_label: impl Into<String>,
    ) -> Self {
        Self {
            signin_lang: None,
            chosen_method: None,
            review: None,
            options: None,
            title: title.into(),
            body: body.into(),
            confirm_label: confirm_label.into(),
            confirm_role: ButtonRole::Destructive,
            badge: true,
            alternative_label: None,
            cancel_label: cancel_label.into(),
            focus: Hit::Cancel,
            focus_moved: false,
            default_action: Some(Outcome::Cancel),
            hover: None,
        }
    }

    /// **Declare the answering button as the default** (ADR-265, row two).
    ///
    /// For a confirmation the person explicitly invoked, of an action that is
    /// *reversible*: archiving a workspace, or moving one to the trash it can
    /// be restored from. Enter accepts; Escape still cancels.
    ///
    /// It is not for anything irreversible, and there is no way to ask for that
    /// by accident: the only other declaration is
    /// [`Self::declaring_no_default`], and a caller that wants Enter to reach a
    /// destructive answer has to write this line and be read on it.
    pub fn defaulting_to_confirm(mut self) -> Self {
        self.default_action = Some(Outcome::Confirm);
        // **The ring starts where Enter answers.** It once stayed on Cancel
        // whatever was declared, so a dialog that Enter confirmed was drawn
        // with Cancel ringed — and a person who pressed Enter on what they
        // saw as Cancel archived a Bot (the first window run of Bots).
        self.focus = Hit::Confirm;
        self
    }

    /// **Declare no default at all** (ADR-265): Enter answers nothing until a
    /// button is deliberately focused.
    ///
    /// For irreversible or high-impact actions. **Its caller is P1.16's
    /// *End the run***: a delegated run that is ended cannot be resumed and
    /// whatever it had not finished will not be produced, which is row four
    /// exactly. It waited a long time for that caller — Koru has no
    /// permanent-delete route anywhere, and the retention sweep is the only
    /// thing that removes bytes — and the wait was the decision rather than
    /// an oversight.
    pub fn declaring_no_default(mut self) -> Self {
        self.default_action = None;
        self
    }

    /// **A question with three answers**, because it has three.
    ///
    /// One asks it: putting a delegated run in the trash when the run
    /// produced results. Two things are being decided at once and they are
    /// not the same decision -- the run goes into the bin either way, and
    /// what happens to its results when the bin is emptied is the person's
    /// to choose *now*, while nothing has happened yet. Asking it as two
    /// dialogs in a row would make the second look like a dialog that had
    /// not taken no for an answer; asking it afterwards would mean asking
    /// about work that was already gone.
    ///
    /// The middle alternative is destructive for deletion dialogs and
    /// secondary for neutral questions created with `asking`.
    /// The corner answer becomes [`ButtonRole::Primary`], because in a
    /// question shaped like this the corner is the safe half and outlining
    /// it in red would say the app thinks it is a mistake. Enter still
    /// answers the declared default -- which is still Cancel unless the
    /// caller says otherwise -- and Tab now walks three buttons rather than
    /// two.
    pub fn with_alternative(mut self, label: impl Into<String>) -> Self {
        self.alternative_label = Some(label.into());
        self.confirm_role = ButtonRole::Primary;
        self
    }

    /// What Enter would do right now, as a value a test can assert on.
    ///
    /// **A fact of the dialog, not of its trigger.** Two modals that look
    /// identical answer the keyboard identically, and this is how a suite pins
    /// that rather than driving a key and inferring it.
    pub fn default_action(&self) -> Option<Outcome> {
        if !self.confirm_enabled() && (self.focus == Hit::Confirm || !self.focus_moved) {
            return None;
        }
        if self.focused_option().is_some() {
            return None;
        }
        match self.focus_moved {
            true => Some(answer(self.focus)),
            false => self.default_action,
        }
    }

    /// **The answer the focus ring is drawn on**, or `None` while none is.
    ///
    /// Always the answer [`Self::default_action`] gives — what Enter presses
    /// is what is ringed — and a test pins that rather than trusting it:
    /// before a key moves the focus the ring is on the declared default, and
    /// a dialog declaring none draws no ring until a button is chosen.
    pub fn focused(&self) -> Option<Outcome> {
        if self.focused_option().is_some() {
            return None;
        }
        match self.focus_moved {
            true => Some(answer(self.focus)),
            false => self.default_action.map(|_| answer(self.focus)),
        }
    }

    /// Where the body is drawn, for a host that publishes it to an
    /// assistive technology as the dialog's text.
    pub fn body_rect(&self, engine: &mut TextEngine, viewport: (f32, f32)) -> Rect {
        let panel = self.panel(engine, viewport);
        let w = Self::body_w(panel.w);
        let title = engine
            .simple_layout_wrapped(&self.title, title_style(), self.title_w(panel.w))
            .height();
        let body = engine
            .simple_layout_wrapped(&self.body, body_style(), w)
            .height();
        Rect::new(panel.x + PAD, panel.y + PAD + title + 8.0, w, body)
    }

    /// **The same dialog for a question that is not destructive**, with an
    /// accented answer and no warning badge.
    ///
    /// Two questions use it: the voice consent step, which asks whether to
    /// download a speech model, and the Cloud move prompt in Manage Profiles.
    /// It belongs here rather than in a fourth copy of the recipe — this type
    /// exists precisely because `ErrorDialog` and `CloseDialog` were already
    /// two — and everything that makes it *this* type still holds. **Enter is
    /// still Cancel**, and that is not an oversight carried over: a modal
    /// appearing under somebody's hands must not read the next Enter as *yes,
    /// spend six hundred megabytes*. What changes is only what the button
    /// looks like, because outlining "Download" in red would say the app
    /// thinks it is a mistake.
    ///
    /// **Both answers are the caller's.** This used to fill in an English
    /// *Cancel*, and a second constructor was added beside it to take a
    /// localized one — which left the voice consent dialog, the only caller of
    /// the first, with an English button in seven languages. Every string a
    /// person reads goes through `koru-i18n`, so there is one constructor and
    /// it asks for both labels (maintainers, 2026-09-23).
    pub fn asking(
        title: impl Into<String>,
        body: impl Into<String>,
        confirm_label: impl Into<String>,
        cancel_label: impl Into<String>,
    ) -> Self {
        Self {
            confirm_role: ButtonRole::Primary,
            badge: false,
            ..Self::localized(title, body, confirm_label, cancel_label)
        }
    }

    /// **The answers as a host publishes them to an assistive technology**:
    /// each answer, its label and where it is drawn, left to right. What
    /// Enter presses is [`Self::default_action`], so a host marks that answer
    /// as the default and the tree says what the keyboard will do. Read-only:
    /// it changes nothing about the dialog.
    pub fn answers(
        &self,
        engine: &mut TextEngine,
        viewport: (f32, f32),
    ) -> Vec<(Outcome, String, Rect)> {
        self.targets(engine, viewport)
            .into_iter()
            .map(|(hit, rect)| (answer(hit), self.label_of(hit).to_owned(), rect))
            .collect()
    }

    /// The Cloud provider controls stand inside the existing modal and participate
    /// in its normal keyboard, hit-testing and accessibility order.
    pub fn for_sign_in(title: &str, body: &str, lang: koru_i18n::Lang) -> Self {
        let mut dialog = Self::asking(
            title,
            body,
            "",
            koru_i18n::t(lang, koru_i18n::Key::RunCancelAction),
        )
        .declaring_no_default();
        dialog.signin_lang = Some(lang);
        dialog
    }

    pub fn take_sign_in_method(&mut self) -> Option<button::SignInMethod> {
        self.chosen_method.take()
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn body(&self) -> &str {
        &self.body
    }

    // ---------------------------------------------------------- geometry

    /// Where the title starts on its line: after the warning mark, when there
    /// is one. Everything under it starts at the padding.
    fn title_inset(&self) -> f32 {
        if self.badge {
            warning_inset(title_style())
        } else {
            0.0
        }
    }

    fn body_w(panel_w: f32) -> f32 {
        (panel_w - PAD * 2.0).max(80.0)
    }

    fn title_w(&self, panel_w: f32) -> f32 {
        (panel_w - PAD * 2.0 - self.title_inset()).max(80.0)
    }

    fn height(&self, engine: &mut TextEngine, panel_w: f32) -> f32 {
        let title = engine
            .simple_layout_wrapped(&self.title, title_style(), self.title_w(panel_w))
            .height();
        let body = engine
            .simple_layout_wrapped(&self.body, body_style(), Self::body_w(panel_w))
            .height();
        let options = self
            .visible_options()
            .map_or(0.0, |o| 12.0 + (o.visible() + 1) as f32 * button::H);
        let notice = self.notice().map_or(0., |s| {
            12. + engine
                .simple_layout_wrapped(s, theme::role::meta(), Self::body_w(panel_w))
                .height()
        });
        let providers = self.signin_lang.map_or(0.0, |lang| {
            let [_, _, email] = button::SignInMethod::rects(
                engine,
                lang,
                Rect::new(0.0, 0.0, Self::body_w(panel_w), 0.0),
                false,
            );
            12.0 + email.y + email.h
        });
        PAD + providers
            + title
            + 8.0
            + body
            + self.review_height()
            + options
            + notice
            + 18.0
            + button::H
            + PAD
    }

    pub fn panel(&self, engine: &mut TextEngine, viewport: (f32, f32)) -> Rect {
        let width = if self.review.is_some() { 490.0 } else { WIDTH };
        let w = width.min(viewport.0 - EDGE * 2.0).max(0.0);
        let h = self.height(engine, w).min(viewport.1 - EDGE * 2.0);
        Rect::new((viewport.0 - w) * 0.5, (viewport.1 - h) * 0.5, w, h)
    }

    /// Which answers this dialog has, left to right. Cancel is always
    /// leftmost and the corner answer always rightmost; the alternative,
    /// when there is one, sits between them.
    fn hits(&self) -> Vec<Hit> {
        if self.confirm_label.is_empty() {
            return vec![Hit::Cancel];
        }
        match self.alternative_label {
            Some(_) => vec![Hit::Cancel, Hit::Alternative, Hit::Confirm],
            None => vec![Hit::Cancel, Hit::Confirm],
        }
    }

    fn label_of(&self, hit: Hit) -> &str {
        match hit {
            Hit::Option(_) => unreachable!(),
            Hit::Cancel => &self.cancel_label,
            Hit::Alternative => self.alternative_label.as_deref().unwrap_or_default(),
            Hit::Confirm => &self.confirm_label,
        }
    }

    /// Every button, laid out **from the right** so the corner answer owns the
    /// corner however wide "Cancel" turns out to be in this language.
    fn targets(&self, engine: &mut TextEngine, viewport: (f32, f32)) -> Vec<(Hit, Rect)> {
        let p = self.panel(engine, viewport);
        let hits = self.hits();
        let widths: Vec<f32> = hits
            .iter()
            .map(|hit| button::button_width(engine, self.label_of(*hit)))
            .collect();
        let y = p.y + p.h - PAD - button::H;
        let rects = button::row_from_right(p.x + p.w - PAD, y, &widths);
        hits.into_iter().zip(rects).collect()
    }

    fn hit_at(&self, engine: &mut TextEngine, viewport: (f32, f32), x: f32, y: f32) -> Option<Hit> {
        if self.picker_page().is_some() {
            return self
                .option_controls(engine, viewport)
                .iter()
                .position(|(_, _, r)| r.contains(x, y))
                .map(Hit::Option);
        }
        self.targets(engine, viewport)
            .into_iter()
            .filter(|(h, _)| *h != Hit::Confirm || self.confirm_enabled())
            .find(|(_, r)| r.contains(x, y))
            .map(|(h, _)| h)
            .or_else(|| {
                self.option_controls(engine, viewport)
                    .iter()
                    .position(|(_, _, r)| r.contains(x, y))
                    .map(Hit::Option)
            })
    }

    // ------------------------------------------------------------- input

    /// **Enter is Cancel unless the focus has been moved.** See the module docs.
    /// Everything else is swallowed, for `ErrorDialog`'s reason: a modal that
    /// let keystrokes through would take dictation during a warning.
    pub fn key(&mut self, key: &Key) -> Outcome {
        if self.picker_key(key) {
            return Outcome::Keep;
        }
        match key {
            Key::Named(NamedKey::Escape) => Outcome::Cancel,
            Key::Named(NamedKey::Tab)
            | Key::Named(NamedKey::ArrowLeft)
            | Key::Named(NamedKey::ArrowRight)
            | Key::Named(NamedKey::ArrowUp | NamedKey::ArrowDown) => {
                let mut hits = self.hits();
                hits.retain(|h| *h != Hit::Confirm || self.confirm_enabled());
                let count = self.signin_lang.map_or(0, |_| 3)
                    + self.review_count()
                    + self
                        .visible_options()
                        .map_or(0, |o| o.visible() + o.actions.len());
                if count > 0 {
                    hits.splice(
                        ..0,
                        (0..count)
                            .filter(|&i| self.option_enabled(i))
                            .map(Hit::Option),
                    );
                } else if matches!(key, Key::Named(NamedKey::ArrowUp | NamedKey::ArrowDown)) {
                    return Outcome::Keep;
                }
                let at = hits.iter().position(|hit| *hit == self.focus).unwrap_or(0);
                let backward =
                    count > 0 && matches!(key, Key::Named(NamedKey::ArrowLeft | NamedKey::ArrowUp));
                self.focus = if !self.focus_moved && count > 0 {
                    hits[if backward { hits.len() - 1 } else { 0 }]
                } else {
                    hits[(at + if backward { hits.len() - 1 } else { 1 }) % hits.len()]
                };
                self.focus_moved = true;
                Outcome::Keep
            }
            // The declared default, or the button that was deliberately
            // focused, and **nothing more** — a modal declaring none leaves
            // Enter inert until somebody has chosen a button.
            Key::Named(NamedKey::Enter) | Key::Named(NamedKey::Space) => {
                if let Some(i) = self.focused_option() {
                    self.activate_option(i);
                    return Outcome::Keep;
                }
                self.default_action().unwrap_or(Outcome::Keep)
            }
            _ => Outcome::Keep,
        }
    }

    /// A press outside does **not** dismiss. The reasoning is `ErrorDialog`'s
    /// and it is stronger here: a stray click must not be able to answer a
    /// question about deleting somebody's work, in either direction.
    pub fn mouse_down(
        &mut self,
        engine: &mut TextEngine,
        viewport: (f32, f32),
        x: f32,
        y: f32,
    ) -> Outcome {
        match self.hit_at(engine, viewport, x, y) {
            Some(Hit::Option(i)) => {
                self.activate_option(i);
                Outcome::Keep
            }
            Some(hit) => answer(hit),
            None if self.picker_page().is_some() => {
                self.activate_picker(None);
                Outcome::Keep
            }
            None => Outcome::Keep,
        }
    }

    pub fn mouse_move(
        &mut self,
        engine: &mut TextEngine,
        viewport: (f32, f32),
        x: f32,
        y: f32,
    ) -> bool {
        let was = self.hover;
        self.hover = self.hit_at(engine, viewport, x, y);
        was != self.hover
    }

    /// The plain arrow either way — Koru does not use the hand cursor
    /// (`docs/features/design/DESIGN.md`). The hit test survives because it is what says which
    /// button a press would land on, and it drives the hover treatment.
    pub fn cursor(&self) -> CursorIcon {
        match self.hover {
            Some(_) => crate::cursor::PRESS,
            None => crate::cursor::IDLE,
        }
    }

    // -------------------------------------------------------------- paint

    pub fn draw(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        viewport: (f32, f32),
    ) {
        let p = theme::p();
        // The scrim first: everything behind this is not answerable until this
        // is.
        scene::fill(
            scene,
            root,
            p.scrim,
            &scene::rect(0.0, 0.0, viewport.0, viewport.1),
        );

        let panel = self.panel(engine, viewport);
        // Held to the end of `draw`: the title, the description and the
        // buttons are the panel's contents, and nest under it in the inspector.
        let _panel = scene::floating_panel_scope(
            scene,
            root,
            panel.x,
            panel.y,
            panel.w,
            panel.h,
            &scene::Panel::popover(RADIUS),
        );

        // A question that destroys nothing has no warning mark: one over *Set
        // up voice input?* would say something is wrong.
        let bx = panel.x + PAD;
        let by = panel.y + PAD;
        if self.badge {
            draw_warning_mark(scene, root, engine, (bx, by), title_style());
        }

        let tx = bx + self.title_inset();
        let tw = self.title_w(panel.w);
        let title = engine.simple_layout_wrapped(&self.title, title_style(), tw);
        {
            let _part = crate::typography::part(
                "Dialog title",
                root,
                Rect::new(tx, by, tw, title.height()),
                title_style(),
                "theme::role::section_heading()",
            );
            scene::draw_layout(scene, root, &title, tx, by, Some(p.text));
        }
        let bw = Self::body_w(panel.w);
        let body = engine.simple_layout_wrapped(&self.body, body_style(), bw);
        {
            let _part = crate::typography::part(
                "Dialog description",
                root,
                Rect::new(bx, by + title.height() + 8.0, bw, body.height()),
                body_style(),
                "theme::role::row()",
            );
            scene::draw_layout(
                scene,
                root,
                &body,
                bx,
                by + title.height() + 8.0,
                Some(p.text_dim),
            );
        }

        if let Some(lang) = self.signin_lang {
            for (i, (label, _, rect)) in self
                .option_controls(engine, viewport)
                .into_iter()
                .enumerate()
            {
                let hot = self.hover == Some(Hit::Option(i));
                let focused = self.focused_option() == Some(i);
                match button::SignInMethod::ALL[i] {
                    button::SignInMethod::Google => {
                        button::draw_google_button(scene, root, engine, rect, label, hot, focused)
                    }
                    button::SignInMethod::Apple => button::draw_apple_button(
                        scene, root, engine, rect, label, hot, focused, true,
                    ),
                    button::SignInMethod::Email => {
                        let line = engine.simple_layout(
                            button::SignInMethod::Email.label(lang),
                            theme::role::meta(),
                        );
                        scene::draw_layout_first_line(
                            scene,
                            root,
                            &line,
                            rect.x,
                            rect.y,
                            Some(p.accent),
                        );
                        if focused {
                            button::focus_stroke(scene, root, p, rect, 4.0, 1.0);
                        }
                    }
                }
            }
        }
        self.draw_review(scene, root, engine, viewport);
        if let Some(o) = self.visible_options() {
            let controls = self.option_controls(engine, viewport);
            let heading = if o.actions.len() > 2 {
                format!(
                    "{} {}/{}",
                    o.heading,
                    self.option_page() + 1,
                    o.rows.len().div_ceil(o.page_size)
                )
            } else {
                o.heading.clone()
            };
            let title = engine.simple_layout(&heading, title_style());
            scene::draw_layout_first_line(
                scene,
                root,
                &title,
                tx,
                controls[self.review_count()].2.y + (button::H - title.height()) * 0.5,
                Some(p.text),
            );
            for (i, (label, checked, r)) in
                controls.into_iter().enumerate().skip(self.review_count())
            {
                let enabled = self.option_enabled(i);
                if enabled && self.hover == Some(Hit::Option(i)) {
                    scene::fill(scene, root, p.hover_tint, &scene::rect(r.x, r.y, r.w, r.h));
                }
                if self.focused_option() == Some(i) {
                    button::focus_stroke(scene, root, p, r, 6.0, 1.0);
                }
                let (x, ink) = if !enabled {
                    (r.x + if checked.is_some() { 30.0 } else { 8.0 }, p.text_dim)
                } else if let Some(on) = checked {
                    let mark = Rect::new(r.x + 4.0, r.y + (r.h - 16.0) * 0.5, 16.0, 16.0);
                    if on {
                        koru_draw::checkbox::ticked(scene, root, mark)
                    } else {
                        koru_draw::checkbox::outline(scene, root, mark, p.checkbox)
                    }
                    (r.x + 30.0, p.text)
                } else {
                    (r.x + 8.0, p.accent)
                };
                let label = engine
                    .elided(label, body_style(), (r.x + r.w - x - 4.).max(1.))
                    .to_owned();
                let line = engine.simple_layout(&label, body_style());
                scene::draw_layout_first_line(
                    scene,
                    root,
                    &line,
                    x,
                    r.y + (r.h - line.height()) * 0.5,
                    Some(ink),
                );
            }
        }
        let ringed = self.focused();
        for (hit, r) in self.targets(engine, viewport) {
            let role = match hit {
                Hit::Option(_) => unreachable!(),
                Hit::Cancel => ButtonRole::Secondary,
                Hit::Alternative if self.badge => ButtonRole::Destructive,
                Hit::Alternative => ButtonRole::Secondary,
                Hit::Confirm => self.confirm_role,
            };
            let label: &str = self.label_of(hit);
            button::draw_button_enabled(
                scene,
                root,
                engine,
                r,
                label,
                role,
                self.hover == Some(hit),
                ringed == Some(answer(hit)),
                hit != Hit::Confirm || self.confirm_enabled(),
            );
        }
        self.draw_picker(scene, root, engine, viewport);
    }
}

#[cfg(test)]
mod tests;

/// The answer a button is. One function, so the pointer and the keyboard
/// cannot come to different conclusions about the same button.
fn answer(hit: Hit) -> Outcome {
    match hit {
        Hit::Option(_) => Outcome::Keep,
        Hit::Cancel => Outcome::Cancel,
        Hit::Alternative => Outcome::Alternative,
        Hit::Confirm => Outcome::Confirm,
    }
}
