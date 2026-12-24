// SPDX-License-Identifier: MPL-2.0

//! Turning an attribute into something drawable.
//!
//! `koru-core` stores *what a thing is* — a date, a reference to a contact, a
//! URL. This decides *how it looks*: which palette, which icon, what caption.
//! Keeping the mapping here rather than in the model is what lets a calendar
//! render the same attribute as a position on a grid instead of a pill.

use std::collections::HashMap;

use parley::Layout;
use peniko::Color;
use vello::Scene;
use vello::kurbo::{Affine, Circle, Line};

use crate::scene::{draw_layout, fill, rrect, stroke};
use crate::theme::{self, Brush};

/// Which palette and icon a pill draws with.
#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug)]
pub enum PillKind {
    Document,
    /// A workspace file referenced from a body (attachment / `@file:`).
    File,
    /// **A folder**, referenced like a page and opened like one: the folder
    /// mark in the color the workspace tree draws that folder's in, and the
    /// document pill's ink for its name. The saved reference does not say it
    /// is a folder — the host does, once it knows what the reference names —
    /// so a pill becomes one after it is resolved, never when it is read.
    Folder(FolderTint),
    Contact,
    Date,
    Link,
    /// A **delegated run**, left behind by the gesture that started it
    /// (delegation roadmap D8). Its own hue, because it is the one pill whose
    /// caption changes on its own while a person watches: what it says is the
    /// run's state, and a run is not a document, a file or a date.
    Run,
    /// A recurring delegation that is currently active.
    Schedule,
    /// The same durable schedule while future firings are paused.
    SchedulePaused,
    /// A passage of an AI reply quoted into the chat's composer (koru-ai
    /// D88): the quote glyph and the passage's start in quotation marks,
    /// in the document pill's neutral ink. Only the composer writes one.
    Quote,
    /// A skill of the chat's agent picked under `$` in the composer (koru-ai
    /// D121): the wrench glyph and the skill's name, in the document pill's
    /// neutral ink. Only the composer writes one.
    Skill,
    /// **Somebody mentioned by name** in the chat's composer: `@` and the
    /// name, with no glyph of its own, in the document pill's neutral ink.
    /// Only the composer writes one, from a choice its host fed the `@`
    /// picker.
    Mention,
    /// A Bot mention, with the host's current avatar choice.
    Bot(u8),
    /// Same face and outline as a Bot mention, with locally projected status.
    Assignment(AssignmentFaces, AssignmentMark),
    /// **A link to something that is not a page**: a Koru AI chat, a project
    /// or a terminal session (ADR-000-objectlinks). One kind for the three,
    /// because they draw alike — the thing's own glyph and its name, in the
    /// document pill's neutral ink, sitting in the sentence with no inset —
    /// and differ only in the glyph. A Bot is not one of them: it wears its
    /// face ([`Bot`](Self::Bot)).
    Object(ObjectGlyph),
}

/// Which thing an [`Object`](PillKind::Object) pill names, which is to say
/// which glyph leads it. The draw crate knows nothing else about them.
#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug)]
pub enum ObjectGlyph {
    /// A Koru AI chat: the glyph a `koru://chat/…` link already wears.
    Chat,
    /// A project: the Projects view's cube.
    Project,
    /// A terminal session.
    Terminal,
}

impl ObjectGlyph {
    pub const ALL: [Self; 3] = [Self::Chat, Self::Project, Self::Terminal];

    pub const fn glyph(self) -> char {
        match self {
            Self::Chat => crate::icons::SPARKLE,
            Self::Project => crate::icons::CUBE,
            Self::Terminal => crate::icons::TERMINAL,
        }
    }
}

/// **The color a folder's mark is drawn in**: the one the workspace tree
/// gives the same folder — the color the person chose for it, the fixed one
/// of a folder kept on disk, or none, which is the tree's quiet default.
///
/// An index into the theme's accents rather than a color, so it can sit in a
/// pill's cache key and the mark follows the theme when it changes.
#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug, Default)]
pub struct FolderTint(u8);

impl FolderTint {
    /// No color of its own: the quiet ink of an unpainted row's icon.
    pub const PLAIN: Self = Self(0);

    /// The tint behind an accent storage token (`"blue"`). Plain for `None`,
    /// and for a token from a newer build's palette, as
    /// [`theme::accent_tone`] answers.
    pub fn of(token: Option<&str>) -> Self {
        token
            .and_then(|token| theme::ACCENT_TOKENS.iter().position(|t| *t == token))
            .map_or(Self::PLAIN, |i| Self(i as u8 + 1))
    }

    /// The color to draw the mark in, or `None` for the quiet default.
    pub fn color(self) -> Option<Color> {
        let i = usize::from(self.0).checked_sub(1)?;
        theme::p().accents.get(i).map(|tone| tone.swatch)
    }
}

/// At most three live participants are painted. Keeping the stack in the
/// cache key lets a membership change repaint even when the count is stable.
#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug)]
pub struct AssignmentFaces {
    faces: [u8; 3],
    initials: [char; 3],
    len: u8,
}

impl From<u8> for AssignmentFaces {
    fn from(face: u8) -> Self {
        Self {
            faces: [face, 0, 0],
            initials: ['\0'; 3],
            len: 1,
        }
    }
}

impl FromIterator<(u8, char)> for AssignmentFaces {
    fn from_iter<T: IntoIterator<Item = (u8, char)>>(iter: T) -> Self {
        let mut stack = Self::from(0);
        for (index, (face, initial)) in iter.into_iter().take(3).enumerate() {
            stack.faces[index] = face;
            stack.initials[index] = initial;
            stack.len = index as u8 + 1;
        }
        stack
    }
}

impl AssignmentFaces {
    pub(crate) fn members(self) -> impl Iterator<Item = (u8, char)> {
        self.faces
            .into_iter()
            .zip(self.initials)
            .take(self.len as usize)
    }

    pub(crate) fn diameter(self, slot: f32, height: f32) -> f32 {
        if self.len > 1 {
            theme::IconSize::L.px(theme::Profile::Desktop).min(height)
        } else {
            slot
        }
    }
}

#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug)]
pub enum AssignmentMark {
    None,
    Working,
    Attention,
    Glyph(char),
    /// The final UTF-8 bytes form an independent target. An authored title
    /// may itself contain a pipe, so the separator is never guessed.
    Artifact {
        glyph: char,
        title_bytes: usize,
    },
}

impl PillKind {
    pub(crate) fn faces(self) -> Option<AssignmentFaces> {
        match self {
            Self::Bot(face) => Some(face.into()),
            Self::Assignment(stack, _) => Some(stack),
            _ => None,
        }
    }

    pub fn palette(self) -> crate::theme::PillPalette {
        let p = crate::theme::p();
        let mut palette = match self {
            Self::Document
            | Self::File
            | Self::Folder(_)
            | Self::Quote
            | Self::Skill
            | Self::Mention
            | Self::Bot(_)
            | Self::Assignment(..)
            | Self::Object(_) => &p.document,
            Self::Contact => &p.contact,
            Self::Date => &p.date,
            Self::Link => &p.link,
            Self::Run | Self::Schedule | Self::SchedulePaused => &p.run,
        }
        .clone();
        if self == Self::Link {
            palette.fg = p.accent;
        }
        palette
    }
}

/// Typography inherited from the block that contains a pill.
///
/// Size, line height and font stack are part of the cache key: a title, body
/// paragraph and chat composer may name the same document with different text.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct PillTextStyle {
    pub size: f32,
    pub line_height: f32,
    pub stack: &'static str,
    /// Space for a pill that has to fit the line it is in: an unbreakable
    /// assignment, including its artifact action, and an inline object,
    /// whose caption can be the opening sentence of a chat.
    assignment_width: u16,
}

impl PillTextStyle {
    pub fn new(size: f32, line_height: f32) -> Self {
        Self {
            size,
            line_height,
            stack: theme::body_stack(),
            assignment_width: u16::MAX,
        }
    }

    pub const fn with_stack(mut self, stack: &'static str) -> Self {
        self.stack = stack;
        self
    }

    pub fn with_assignment_width(mut self, width: f32) -> Self {
        // Share fitted layouts across adjacent resize steps without ever
        // rounding above the actual line width.
        self.assignment_width = ((width.max(80.) as u16) / 8) * 8;
        self
    }

    pub(crate) fn width_for(self, kind: PillKind) -> u16 {
        if matches!(kind, PillKind::Assignment(..) | PillKind::Object(_)) {
            self.assignment_width
        } else {
            u16::MAX
        }
    }

    pub fn body() -> Self {
        let body = theme::role::body().metrics;
        Self::new(body.size, body.line_height)
    }

    fn key(self) -> (u32, u32, &'static str) {
        (self.size.to_bits(), self.line_height.to_bits(), self.stack)
    }
}

/// Everything needed to paint one pill, shaped once and retained in the
/// per-view cache.
pub struct PillVisual {
    pub width: f32,
    pub height: f32,
    /// Inset on each horizontal edge. Document and link pills deliberately
    /// have none: surrounding space belongs to the document text.
    pub horizontal_padding: f32,
    /// The portion above the shared text baseline. Parley treats an inline
    /// box's reported height as ascent, while painting uses the full height.
    pub inline_ascent: f32,
    pub label_baseline: f32,
    pub label_descent: f32,
    /// Cap-height icon column. Zero only when no icon is needed.
    pub icon_slot: f32,
    /// Horizontal advance of the icon or the whole overlapping face stack.
    pub(crate) leading_width: f32,
    pub(crate) avatar_diameter: f32,
    pub label: Layout<Brush>,
    /// Scheme glyph for links or a leading emoji for documents. Other kinds
    /// draw their icon as vectors.
    pub icon: Option<Layout<Brush>>,
    pub avatar: Option<Scene>,
    pub(crate) artifact: Option<Layout<Brush>>,
}

impl PillVisual {
    /// Both hosts use the same split that draws the divider. The avatar,
    /// Bot label and leading padding belong to the thread.
    pub fn artifact_rect(&self, at: crate::geometry::Rect) -> Option<crate::geometry::Rect> {
        self.artifact.as_ref()?;
        let split = self.horizontal_padding
            + self.leading_width
            + theme::PILL_ICON_GAP * 2.0
            + self.label.width();
        (at.w > split).then(|| crate::geometry::Rect::new(at.x + split, at.y, at.w - split, at.h))
    }
}

pub(crate) type PillKey = (
    PillKind,
    String,
    Option<String>,
    u32,
    u32,
    &'static str,
    u16,
);

/// Visuals keyed by every input that affects shaping or icon choice.
#[derive(Default)]
pub struct PillCache(pub(crate) HashMap<PillKey, PillVisual>);

impl PillCache {
    pub fn clear(&mut self) {
        self.0.clear();
    }

    pub fn get(&self, kind: PillKind, label: &str, url: Option<&str>) -> Option<&PillVisual> {
        self.get_with_style(kind, label, url, PillTextStyle::body())
    }

    pub fn get_with_style(
        &self,
        kind: PillKind,
        label: &str,
        url: Option<&str>,
        style: PillTextStyle,
    ) -> Option<&PillVisual> {
        self.0.get(&Self::key(kind, label, url, style))
    }

    pub(crate) fn key(
        kind: PillKind,
        label: &str,
        url: Option<&str>,
        style: PillTextStyle,
    ) -> PillKey {
        let (size, line_height, stack) = style.key();
        (
            kind,
            label.to_owned(),
            url.map(str::to_owned),
            size,
            line_height,
            stack,
            style.width_for(kind),
        )
    }
}

/// Everything needed to draw one pill, resolved once per rebuild.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct PillInfo {
    pub kind: PillKind,
    pub label: String,
    /// A reference whose target could not be found. Still drawn — as a
    /// placeholder — because a target may live in a profile that is closed or
    /// unreadable, which is an ordinary state rather than an error.
    pub dangling: bool,
    /// This routed document currently lives in its workspace's trash. It stays
    /// a document pill for activation and palette purposes; only its icon and
    /// destination change.
    pub trashed: bool,
    /// A link's target, cached so the tooltip and Ctrl+click never read the
    /// document while drawing a frame.
    pub url: Option<String>,
    /// Opaque document storage id for a routed document pill.
    /// Drawing never interprets them; the host uses them to refresh captions
    /// from manifest entries without making the draw crate depend on the model.
    pub entity: Option<String>,
}

/// **Whether a pill's avatar is faded with its caption**: a dimmed Bot — a
/// link to a Bot this device does not have, or one that was archived or
/// deleted (ADR-000-objectlinks). An assignment's avatar in a finished row
/// keeps its strength, as it always has.
pub(crate) fn fades_avatar(kind: PillKind, dimmed: bool) -> bool {
    dimmed && matches!(kind, PillKind::Bot(_))
}

/// Paint a measured pill at its inline-box origin.
#[allow(clippy::too_many_arguments)]
pub fn draw(
    scene: &mut Scene,
    root: Affine,
    kind: PillKind,
    trashed: bool,
    dangling: bool,
    visual: &PillVisual,
    x: f32,
    y: f32,
    dimmed: bool,
    hovered: bool,
    selected: bool,
) {
    let palette = kind.palette();
    let first = kind.faces().map(|stack| stack.faces[0]);
    let foreground = match first {
        Some(face) => {
            theme::p().accents
                [crate::face::ROWS[face as usize % crate::face::ROWS.len()].accent as usize]
                .ink
        }
        _ => palette.fg,
    };
    let alpha = if dimmed { 0.5 } else { 1.0 };
    if let Some(face) = first {
        draw_bot_chip_outline(
            scene,
            root,
            face,
            crate::geometry::Rect::new(x, y, visual.width, visual.height),
            hovered,
        );
    }
    let slot = visual.icon_slot;
    let gap = if slot > 0.0 {
        theme::PILL_ICON_GAP
    } else {
        0.0
    };
    let label_x = x + visual.horizontal_padding + visual.leading_width + gap;
    let label_y = y + visual.inline_ascent - visual.label_baseline;
    let baseline_y = label_y + visual.label_baseline;
    let icon_x = x + visual.horizontal_padding;
    let icon_color = foreground.multiply_alpha(alpha);

    // File state icons win over the cached glyph: trash when binned, a broken
    // mark when the target is gone. Live files keep the measured FILE glyph.
    if let Some(avatar) = &visual.avatar {
        let diameter = visual.avatar_diameter;
        let avatar_y = y + (visual.height - diameter) * 0.5;
        let place = root * Affine::translate((icon_x as f64, avatar_y as f64));
        // An appended scene is painted at full strength whatever `alpha`
        // says, so a Bot this device does not have would dim its name and
        // keep a bright face. Its face goes through an opacity group at the
        // caption's alpha; one avatar's worth of texture, and only for a
        // dimmed Bot.
        let faded = fades_avatar(kind, dimmed);
        if faded {
            let edge = f64::from(diameter) + 1.0;
            crate::scene::fade_layer(
                scene,
                place,
                alpha,
                &vello::kurbo::Rect::new(-1.0, -1.0, edge, edge),
            );
        }
        scene.append(avatar, Some(place));
        if faded {
            scene.pop_layer();
        }
        if let PillKind::Assignment(_, mark) = kind {
            match mark {
                AssignmentMark::Working | AssignmentMark::Attention => {
                    let dot = crate::scene::circle(
                        icon_x + visual.leading_width,
                        avatar_y + diameter - slot * 0.14,
                        slot * 0.16,
                    );
                    let color = if mark == AssignmentMark::Working {
                        theme::p().success
                    } else {
                        theme::p().accent
                    };
                    fill(scene, root, color.multiply_alpha(alpha), &dot);
                }
                AssignmentMark::Artifact { .. } => {
                    if let (Some(icon), Some(title), Some(part)) = (
                        &visual.icon,
                        &visual.artifact,
                        visual.artifact_rect(crate::geometry::Rect::new(
                            x,
                            y,
                            visual.width,
                            visual.height,
                        )),
                    ) {
                        fill(
                            scene,
                            root,
                            theme::p().panel_border,
                            &crate::scene::rect(part.x, y + (visual.height - slot) * 0.5, 1., slot),
                        );
                        let gx = part.x + gap + (slot - icon.width()) * 0.5;
                        draw_layout(
                            scene,
                            root,
                            icon,
                            gx,
                            y + (visual.height - icon.height()) * 0.5,
                            Some(icon_color),
                        );
                        let top = baseline_y
                            - title
                                .get(0)
                                .map_or(visual.label_baseline, |l| l.metrics().baseline);
                        draw_layout(
                            scene,
                            root,
                            title,
                            part.x + slot + gap * 2.,
                            top,
                            Some(icon_color),
                        );
                    }
                }
                AssignmentMark::Glyph(_) => {
                    if let Some(icon) = &visual.icon {
                        let gx = label_x + visual.label.width() + gap + (slot - icon.width()) * 0.5;
                        let gy = y + (visual.height - icon.height()) * 0.5;
                        draw_layout(scene, root, icon, gx, gy, Some(icon_color));
                    }
                }
                AssignmentMark::None => {}
            }
        }
    } else if kind == PillKind::File && (trashed || dangling) {
        if trashed {
            draw_trash_icon(scene, root, icon_x, baseline_y, slot, icon_color);
        } else {
            draw_broken_file_icon(scene, root, icon_x, baseline_y, slot, icon_color);
        }
    } else if matches!(kind, PillKind::Folder(_)) && trashed {
        // A folder in the bin says so before it says which folder it was.
        draw_trash_icon(scene, root, icon_x, baseline_y, slot, icon_color);
    } else if let Some(icon) = &visual.icon {
        let gx = icon_x + (slot - icon.width()) * 0.5;
        let gy = if kind == PillKind::Document {
            let emoji_baseline = icon
                .lines()
                .next()
                .map(|line| line.metrics().baseline)
                .unwrap_or(icon.height());
            baseline_y - emoji_baseline
        } else {
            baseline_y - icon.height()
        };
        // Links and file glyphs inherit the pill foreground; document emoji
        // keep theirs; a folder's mark wears the color its tree row does.
        let brush = match kind {
            PillKind::Document => None,
            PillKind::Folder(tint) => Some(
                tint.color()
                    .map_or(icon_color, |color| color.multiply_alpha(alpha)),
            ),
            _ => Some(icon_color),
        };
        draw_layout(scene, root, icon, gx, gy, brush);
    } else if kind == PillKind::Document && trashed {
        draw_trash_icon(scene, root, icon_x, baseline_y, slot, icon_color);
    } else if kind != PillKind::Link && kind != PillKind::Mention {
        draw_icon(scene, root, kind, icon_x, baseline_y, slot, icon_color);
    }

    draw_layout(
        scene,
        root,
        &visual.label,
        label_x,
        label_y,
        Some(foreground.multiply_alpha(alpha)),
    );

    // A missing file reads as dead at a glance: strikethrough the caption.
    if kind == PillKind::File && dangling {
        let strike_y = (baseline_y - visual.label_baseline * 0.35) as f64;
        stroke(
            scene,
            root,
            palette.fg.multiply_alpha(alpha),
            1.0,
            &Line::new(
                (label_x as f64, strike_y),
                ((label_x + visual.label.width()) as f64, strike_y),
            ),
        );
    }

    if (hovered || selected) && !matches!(kind, PillKind::Bot(_) | PillKind::Assignment(..)) {
        let underline_y = (baseline_y + 1.5) as f64;
        stroke(
            scene,
            root,
            palette.fg.multiply_alpha(alpha),
            1.0,
            &Line::new(
                (icon_x as f64, underline_y),
                ((label_x + visual.label.width()) as f64, underline_y),
            ),
        );
    }
}

/// The same boundary for an inline Bot box and a sent mention's text span.
pub fn draw_bot_chip_outline(
    scene: &mut Scene,
    root: Affine,
    face: u8,
    at: crate::geometry::Rect,
    hovered: bool,
) {
    if !hovered {
        return;
    }
    let tone = &theme::p().accents
        [crate::face::ROWS[face as usize % crate::face::ROWS.len()].accent as usize];
    let shape = rrect(
        at.x + 0.5,
        at.y + 0.5,
        (at.w - 1.0).max(0.0),
        (at.h - 1.0).max(0.0),
        at.h * 0.5,
    );
    fill(scene, root, tone.fill.multiply_alpha(0.15), &shape);
    stroke(
        scene,
        root,
        tone.ink.multiply_alpha(0.65),
        theme::BORDER_W,
        &shape,
    );
}

/// A border belongs to the avatar even while its surrounding mention rests.
pub fn draw_bot_avatar_border(
    scene: &mut Scene,
    root: Affine,
    face: u8,
    at: crate::geometry::Rect,
) {
    let tone = &theme::p().accents
        [crate::face::ROWS[face as usize % crate::face::ROWS.len()].accent as usize];
    stroke(
        scene,
        root,
        tone.ink.multiply_alpha(0.5),
        theme::BORDER_W,
        &rrect(
            at.x + 0.5,
            at.y + 0.5,
            (at.w - 1.0).max(0.0),
            (at.h - 1.0).max(0.0),
            at.h * 0.28,
        ),
    );
}

fn draw_trash_icon(
    scene: &mut Scene,
    root: Affine,
    x: f32,
    baseline_y: f32,
    width: f32,
    color: Color,
) {
    let body_w = width * 0.70;
    let body_h = width * 0.72;
    let left = x + (width - body_w) * 0.5;
    let top = baseline_y - body_h;
    stroke(
        scene,
        root,
        color,
        1.0,
        &rrect(left, top, body_w, body_h, width * 0.10),
    );
    let lid_y = top - width * 0.18;
    stroke(
        scene,
        root,
        color,
        1.0,
        &Line::new(
            ((left - width * 0.08) as f64, lid_y as f64),
            ((left + body_w + width * 0.08) as f64, lid_y as f64),
        ),
    );
    stroke(
        scene,
        root,
        color,
        1.0,
        &Line::new(
            ((x + width * 0.38) as f64, (lid_y - width * 0.12) as f64),
            ((x + width * 0.62) as f64, (lid_y - width * 0.12) as f64),
        ),
    );
}

/// A file whose target is gone: the page outline with a diagonal break.
fn draw_broken_file_icon(
    scene: &mut Scene,
    root: Affine,
    x: f32,
    baseline_y: f32,
    width: f32,
    color: Color,
) {
    let top = baseline_y - width;
    let inset = width * 0.08;
    stroke(
        scene,
        root,
        color,
        1.0,
        &rrect(x + inset, top, width - inset * 2.0, width, width * 0.12),
    );
    stroke(
        scene,
        root,
        color,
        1.25,
        &Line::new(
            ((x + width * 0.22) as f64, (top + width * 0.78) as f64),
            ((x + width * 0.78) as f64, (top + width * 0.22) as f64),
        ),
    );
}

/// Draw the vector icon used by document, contact and date pills.
pub fn draw_icon(
    scene: &mut Scene,
    root: Affine,
    kind: PillKind,
    x: f32,
    baseline_y: f32,
    width: f32,
    color: Color,
) {
    let top = baseline_y - width;
    let cy = baseline_y - width * 0.5;
    match kind {
        // `Run` never reaches here in practice — its glyph is measured with
        // the visual, like a file's — but a pill with no font is still a pill,
        // and the page mark is the honest fallback for "a reference".
        PillKind::Document
        | PillKind::File
        | PillKind::Folder(_)
        | PillKind::Run
        | PillKind::Schedule
        | PillKind::SchedulePaused
        | PillKind::Quote
        | PillKind::Skill
        // An object's glyph is measured with the visual, like a run's.
        | PillKind::Object(_)
        // A mention has no glyph: its caption starts with `@`. Never reached
        // (its slot is zero wide), and the page mark is the fallback here.
        | PillKind::Mention | PillKind::Bot(_) | PillKind::Assignment(..) => {
            let inset = width * 0.08;
            stroke(
                scene,
                root,
                color,
                1.0,
                &rrect(x + inset, top, width - inset * 2.0, width, width * 0.12),
            );
            for i in 0..2 {
                let line_y = top + width * (0.38 + 0.24 * i as f32);
                stroke(
                    scene,
                    root,
                    color,
                    1.0,
                    &Line::new(
                        ((x + width * 0.28) as f64, line_y as f64),
                        ((x + width * 0.72) as f64, line_y as f64),
                    ),
                );
            }
        }
        PillKind::Contact => {
            let radius = width * 0.22;
            fill(
                scene,
                root,
                color,
                &Circle::new(
                    ((x + width * 0.5) as f64, (cy - width * 0.18) as f64),
                    radius as f64,
                ),
            );
            fill(
                scene,
                root,
                color,
                &rrect(
                    x + width * 0.14,
                    cy + width * 0.06,
                    width * 0.72,
                    width * 0.38,
                    width * 0.2,
                ),
            );
        }
        PillKind::Date => {
            let height = width * 1.05;
            let top = cy - height * 0.5;
            let tab = width * 0.28;
            let body_top = top + tab * 0.45;
            stroke(
                scene,
                root,
                color,
                1.0,
                &rrect(
                    x + width * 0.06,
                    body_top,
                    width * 0.88,
                    height - tab * 0.45,
                    width * 0.12,
                ),
            );
            for i in 0..2 {
                let tab_x = x + width * (0.3 + 0.4 * i as f32);
                stroke(
                    scene,
                    root,
                    color,
                    1.0,
                    &Line::new(
                        (tab_x as f64, top as f64),
                        (tab_x as f64, (body_top + tab * 0.15) as f64),
                    ),
                );
            }
            let rule_y = top + height * 0.42;
            stroke(
                scene,
                root,
                color,
                1.0,
                &Line::new(
                    ((x + width * 0.12) as f64, rule_y as f64),
                    ((x + width * 0.88) as f64, rule_y as f64),
                ),
            );
        }
        PillKind::Link => {
            // Normally a Phosphor scheme glyph is cached with the visual.
            let radius = width * 0.28;
            for (dx, dy) in [(-0.16, 0.16), (0.16, -0.16)] {
                let circle_x = x + width * (0.5 + dx);
                let circle_y = cy + width * dy;
                stroke(
                    scene,
                    root,
                    color,
                    1.0,
                    &Circle::new((circle_x as f64, circle_y as f64), radius as f64),
                );
            }
            stroke(
                scene,
                root,
                color,
                1.0,
                &Line::new(
                    ((x + width * 0.32) as f64, (cy + width * 0.1) as f64),
                    ((x + width * 0.68) as f64, (cy - width * 0.1) as f64),
                ),
            );
        }
    }
}
