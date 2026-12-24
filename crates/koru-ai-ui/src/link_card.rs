// SPDX-License-Identifier: MPL-2.0

//! **A link in the conversation shows the document's link card** (koru-ai
//! D95): rest the pointer on a link in a reply — in its text or in one of
//! its tables' cells — and the card a document shows over a link comes up
//! under it. It is the document's own card
//! ([`koru_editor::draw::draw_link_card`]): the same panel, place, wait and
//! buttons. Only the second button differs. A reply cannot be edited, so
//! where the document has its pencil the chat has **open**, which does what
//! clicking the link does ([`LinkCardAction::Open`]).
//!
//! The card reads the link's address — never the markdown that wrote it —
//! as the document's does. **Copy** copies the address. The card goes when the pointer leaves both the link and the card,
//! on Escape or any other key, and on a scroll.
//!
//! **A local folder's card also opens it in a terminal** (Steven,
//! 2026-12-18): when the link is a path to a folder on this computer, a
//! shell button sits right of *open*, and a press opens the person's usual
//! shell in that folder as a tab — the same request a Bot's terminal link
//! makes ([`crate::OpenTerminal`]).

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use koru_draw::geometry::Rect;
use koru_draw::icons;
use koru_draw::text::TextEngine;
use koru_draw::theme;
use koru_editor::draw::{
    LinkCardAction, LinkCardGeom, LinkCardHit, draw_link_card, link_card_geom_with,
    link_card_label_with,
};
use koru_i18n::{Key, Lang, t};
use koru_ui::{Anchor, Menu, MenuItem};
use parley::editing::{Cursor, Selection};
use parley::layout::Affinity;
use vello::Scene;
use vello::kurbo::Affine;
use winit::keyboard::{Key as WinitKey, NamedKey};
use winit::window::CursorIcon;

/// A link in the conversation, as its card needs it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ConversationLink {
    pub url: String,
    /// The line box of the link the pointer is on, which the card hangs
    /// from.
    pub anchor: Rect,
}

impl ConversationLink {
    /// The link `hit` found in a layout drawn at `(ox, oy)`, anchored on
    /// the line of it under `pointer`.
    pub fn from_hit(
        hit: &koru_markdown::LinkHit<'_>,
        (ox, oy): (f32, f32),
        pointer: (f32, f32),
    ) -> Self {
        let (x, y) = (ox + hit.origin.0, oy + hit.origin.1);
        let selection = Selection::new(
            Cursor::from_byte_index(hit.layout, hit.range.start, Affinity::Downstream),
            Cursor::from_byte_index(hit.layout, hit.range.end, Affinity::Upstream),
        );
        let mut boxes = Vec::new();
        selection.geometry_with(hit.layout, |bb, _| {
            boxes.push(Rect::new(
                x + bb.x0 as f32,
                y + bb.y0 as f32,
                (bb.x1 - bb.x0) as f32,
                (bb.y1 - bb.y0) as f32,
            ));
        });
        let anchor = boxes
            .iter()
            .find(|line| pointer.1 >= line.y && pointer.1 < line.y + line.h)
            .or(boxes.first())
            .copied()
            .unwrap_or(Rect::new(pointer.0, pointer.1, 1.0, 1.0));
        Self {
            url: hit.url.to_owned(),
            anchor,
        }
    }
}

/// The card's state: which link the pointer rests on, since when, and
/// where the card was drawn once it showed.
#[derive(Default)]
pub(crate) struct LinkCard {
    hovered: Option<Hovered>,
}

struct Hovered {
    link: ConversationLink,
    since: Instant,
    /// Set once [`LinkCard::maintain`] has seen the wait end, so the frame
    /// that shows the card is asked for exactly once.
    shown: bool,
    drawn: Option<LinkCardGeom>,
    /// The folder the link is a path to, when it is one on this computer:
    /// the card has the shell button. Asked once, when the pointer comes.
    folder: Option<PathBuf>,
    /// Where the page's preview hangs from the card, once drawn
    /// (2026-11-27). Part of the card: the pointer may rest on it, and a
    /// press on it opens the link.
    panel: Option<Rect>,
}

/// **The page a link leads to**, as its card shows it above the address:
/// its picture (once loaded), site, title and description.
pub(crate) struct PagePreview<'a> {
    pub preview: &'a crate::link_preview::Preview,
    /// The page's picture once it has loaded; `None` while it is on its
    /// way, when its room is kept.
    pub image: Option<&'a crate::LoadedImage>,
    /// Whether the page names a picture at all.
    pub has_image: bool,
}

/// The preview panel's narrowest and widest.
const PANEL_MIN_W: f32 = 280.0;
const PANEL_MAX_W: f32 = 360.0;
const PANEL_PAD: f32 = 12.0;
const PANEL_GAP: f32 = 4.0;

/// How long the pointer rests before the card comes up — the document's
/// wait (`theme::motion::tooltip`).
fn wait() -> Duration {
    theme::motion::tooltip().hover_delay
}

impl LinkCard {
    /// The pointer moved to `pointer`, over `under`. Whether what is drawn
    /// changed: the link lit, or the card shown or gone.
    pub fn track(
        &mut self,
        under: Option<ConversationLink>,
        pointer: (f32, f32),
        now: Instant,
    ) -> bool {
        // Bot identities and agent skill/command chips are not URL previews.
        // Preserve normal document/web cards, including their crossing-to-card
        // behavior.
        if under.as_ref().is_some_and(|link| {
            matches!(
                koru_link::parse(&link.url),
                Ok(koru_link::KoruLink::Bot { .. }
                    | koru_link::KoruLink::Skill { .. }
                    | koru_link::KoruLink::Command { .. })
            )
        }) {
            return self.hide();
        }
        // On its way onto the card the pointer leaves the link: the card
        // stays while it is over it, as the document's does.
        if self
            .card_rect(now)
            .is_some_and(|card| card.contains(pointer.0, pointer.1))
        {
            return false;
        }
        let same = match (&self.hovered, &under) {
            (Some(hovered), Some(link)) => hovered.link == *link,
            (None, None) => true,
            _ => false,
        };
        if same {
            return false;
        }
        self.hovered = under.map(|link| Hovered {
            folder: local_folder(&link.url),
            link,
            since: now,
            shown: false,
            drawn: None,
            panel: None,
        });
        true
    }

    /// Whether the card is up: the pointer has rested on the link for the
    /// document's wait.
    pub fn visible(&self, now: Instant) -> bool {
        self.hovered
            .as_ref()
            .is_some_and(|hovered| now.duration_since(hovered.since) > wait())
    }

    /// The address of the link whose card is up.
    pub fn shown_url(&self, now: Instant) -> Option<&str> {
        self.visible(now)
            .then(|| {
                self.hovered
                    .as_ref()
                    .map(|hovered| hovered.link.url.as_str())
            })
            .flatten()
    }

    /// Where the card is, once it is up and has been drawn — its page's
    /// preview with it, and what lies between the two.
    pub fn card_rect(&self, now: Instant) -> Option<Rect> {
        let hovered = self.visible(now).then_some(self.hovered.as_ref()?)?;
        let card = hovered.drawn?.rect;
        Some(match hovered.panel {
            Some(panel) => {
                let x = card.x.min(panel.x);
                let y = card.y.min(panel.y);
                Rect::new(
                    x,
                    y,
                    (card.x + card.w).max(panel.x + panel.w) - x,
                    (card.y + card.h).max(panel.y + panel.h) - y,
                )
            }
            None => card,
        })
    }

    /// When the card should come up, while the pointer is still waiting.
    pub fn deadline(&self) -> Option<Instant> {
        self.hovered
            .as_ref()
            .filter(|hovered| !hovered.shown)
            .map(|hovered| hovered.since + wait() + Duration::from_millis(1))
    }

    /// Whether the card has just come up and needs a frame.
    pub fn maintain(&mut self, now: Instant) -> bool {
        let visible = self.visible(now);
        match &mut self.hovered {
            Some(hovered) if visible && !hovered.shown => {
                hovered.shown = true;
                true
            }
            _ => false,
        }
    }

    /// Pretend the pointer has rested `for_` longer than it has, so a test
    /// need not sleep through the wait.
    #[cfg(test)]
    pub fn rest(&mut self, for_: Duration) {
        if let Some(hovered) = &mut self.hovered {
            hovered.since -= for_;
        }
    }

    /// The folder the card's shell button opens, while the card is up for
    /// a path to a folder on this computer.
    pub fn folder(&self, now: Instant) -> Option<&PathBuf> {
        self.visible(now)
            .then(|| self.hovered.as_ref()?.folder.as_ref())
            .flatten()
    }

    /// Let the card and the lit link go. Whether one was there.
    pub fn hide(&mut self) -> bool {
        self.hovered.take().is_some()
    }

    /// What of the card is under `(x, y)`, and the link it is for.
    ///
    /// Only the drawn URL bar and the OpenGraph preview panel claim clicks:
    /// when the preview sits above the link and the URL bar below it, the
    /// link itself sits in the gap between them and must still open when
    /// clicked.
    pub fn hit(&self, x: f32, y: f32, now: Instant) -> Option<(LinkCardHit, &ConversationLink)> {
        if !self.visible(now) {
            return None;
        }
        let hovered = self.hovered.as_ref()?;
        // The page's preview opens the link, as its *Open* does.
        if hovered.panel.is_some_and(|panel| panel.contains(x, y)) {
            return Some((LinkCardHit::Action, &hovered.link));
        }
        let hit = hovered.drawn?.hit(x, y);
        (hit != LinkCardHit::None).then_some((hit, &hovered.link))
    }

    /// The card's buttons and their names, for a screen reader: copy, then
    /// open (or reveal in the file manager for a local folder), then — for a
    /// local folder — open in a terminal.
    pub fn buttons(&self, lang: Lang, now: Instant) -> Vec<(Rect, &'static str)> {
        let Some(hovered) = self.visible(now).then(|| self.hovered.as_ref()).flatten() else {
            return Vec::new();
        };
        let Some(card) = hovered.drawn else {
            return Vec::new();
        };
        let open_label = if hovered.folder.is_some() {
            t(lang, reveal_label_key())
        } else {
            t(lang, Key::AiLinkOpen)
        };
        let mut buttons = vec![
            (card.copy, t(lang, Key::AiLinkCopy)),
            (card.action, open_label),
        ];
        if let Some(shell) = card.shell {
            buttons.push((shell, t(lang, Key::AiLinkOpenInTerminal)));
        }
        buttons
    }

    /// Draw the card, once it is up, inside `bounds` — with its page's
    /// `preview` when there is one.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        bounds: Rect,
        pointer: (f32, f32),
        now: Instant,
        preview: Option<PagePreview<'_>>,
    ) {
        if !self.visible(now) {
            return;
        }
        let Some(hovered) = &mut self.hovered else {
            return;
        };
        let shell = hovered.folder.is_some();
        let label = link_card_label_with(
            engine,
            &crate::file_citations::address_for_card(&hovered.link.url),
            bounds.w,
            shell,
        );
        let card = match hovered.drawn {
            Some(card) => LinkCardGeom::in_rect_with(card.rect, shell),
            None => link_card_geom_with(
                label.width(),
                label.height(),
                hovered.link.anchor,
                bounds,
                shell,
            ),
        };
        hovered.drawn = Some(card);
        draw_link_card(
            scene,
            root,
            engine,
            &card,
            &label,
            LinkCardAction::Open,
            pointer,
        );
        hovered.panel = preview.and_then(|preview| {
            draw_page_preview(
                scene,
                root,
                engine,
                &preview,
                card.rect,
                hovered.link.anchor,
                bounds,
                pointer,
            )
        });
    }
}

/// The folder `url` is a path to, when it is a folder on this computer.
fn local_folder(url: &str) -> Option<PathBuf> {
    crate::file_citations::path_from_link(url).filter(|path| is_local_folder(path))
}

#[cfg(test)]
thread_local! {
    static TEST_EXISTING_DIRS: std::cell::RefCell<Option<std::collections::HashSet<PathBuf>>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub(crate) fn set_test_existing_dirs(dirs: Option<Vec<PathBuf>>) {
    TEST_EXISTING_DIRS.with(|slot| {
        *slot.borrow_mut() = dirs.map(|items| items.into_iter().collect());
    });
}

pub(crate) fn is_local_folder(path: &Path) -> bool {
    #[cfg(test)]
    {
        if let Some(found) =
            TEST_EXISTING_DIRS.with(|slot| slot.borrow().as_ref().map(|known| known.contains(path)))
        {
            return found;
        }
    }
    path.is_dir()
}

/// Actions offered when clicking a local file or folder reference in a chat
/// reply.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum FileLinkAction {
    OpenFile,
    OpenInDefaultApp,
    OpenInTerminal,
    Reveal,
    CopyPath,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct FileLinkMenuItem {
    pub action: FileLinkAction,
    pub label: &'static str,
}

impl MenuItem for FileLinkMenuItem {
    fn label(&self) -> Cow<'_, str> {
        Cow::Borrowed(self.label)
    }

    fn icon(&self) -> Option<char> {
        Some(match self.action {
            FileLinkAction::OpenFile => icons::DOCUMENT,
            FileLinkAction::OpenInDefaultApp => icons::POP_OUT,
            FileLinkAction::OpenInTerminal => icons::TERMINAL,
            FileLinkAction::Reveal => icons::FOLDER,
            FileLinkAction::CopyPath => icons::COPY,
        })
    }
}

/// Floating options menu opened when clicking a local file reference in chat.
pub(crate) struct FileLinkMenu {
    pub(crate) path: PathBuf,
    pub(crate) menu: Menu<FileLinkMenuItem>,
}

pub fn reveal_label_key() -> Key {
    #[cfg(windows)]
    {
        Key::AiFileLinkRevealExplorer
    }
    #[cfg(target_os = "macos")]
    {
        Key::AiFileLinkRevealFinder
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        Key::AiFileLinkShowInFolder
    }
}

impl crate::ChatSurface {
    /// Open the local-file action menu at `at` for a clicked file or folder
    /// reference in a chat reply.
    pub(crate) fn open_file_link_menu(&mut self, path: PathBuf, at: (f32, f32)) -> bool {
        self.dismiss_popovers();
        self.link_card.hide();
        let is_dir = is_local_folder(&path);
        let mut items = Vec::with_capacity(4);
        if is_dir {
            items.push(FileLinkMenuItem {
                action: FileLinkAction::OpenInTerminal,
                label: t(self.lang, Key::AiLinkOpenInTerminal),
            });
        } else {
            items.push(FileLinkMenuItem {
                action: FileLinkAction::OpenFile,
                label: t(self.lang, Key::AiFileLinkOpen),
            });
            items.push(FileLinkMenuItem {
                action: FileLinkAction::OpenInDefaultApp,
                label: t(self.lang, Key::AiFileLinkOpenDefaultApp),
            });
        }
        if self.reveal_paths_offered {
            items.push(FileLinkMenuItem {
                action: FileLinkAction::Reveal,
                label: t(self.lang, reveal_label_key()),
            });
        }
        items.push(FileLinkMenuItem {
            action: FileLinkAction::CopyPath,
            label: t(self.lang, Key::AiFileLinkCopyPath),
        });
        let enabled = vec![true; items.len()];
        let mut menu = Menu::aligned(&mut self.engine, at, items, Anchor::Cursor);
        menu.step(&enabled, 1);
        self.file_link_menu = Some(FileLinkMenu { path, menu });
        true
    }

    pub(crate) fn file_link_menu_mouse_move(
        &mut self,
        x: f32,
        y: f32,
        old_cursor: CursorIcon,
    ) -> Option<bool> {
        let viewport = self.menu_viewport();
        let menu = &mut self.file_link_menu.as_mut()?.menu;
        let next = menu.item_at(viewport, x, y);
        let changed = menu.hover != next;
        menu.hover = next;
        Some(changed || old_cursor != self.cursor_icon())
    }

    pub(crate) fn file_link_menu_mouse_down(&mut self, x: f32, y: f32) -> Option<bool> {
        let viewport = self.menu_viewport();
        let hit = self.file_link_menu.as_ref()?.menu.item_at(viewport, x, y);
        if let Some(item) = hit {
            return Some(self.activate_file_link_menu_item(item));
        }
        self.file_link_menu = None;
        Some(true)
    }

    pub(crate) fn file_link_menu_key(&mut self, key: &WinitKey) -> Option<bool> {
        let menu = self.file_link_menu.as_mut()?;
        match key {
            WinitKey::Named(NamedKey::Escape) => {
                self.file_link_menu = None;
                Some(true)
            }
            WinitKey::Named(NamedKey::ArrowUp | NamedKey::ArrowDown) => {
                let delta = if matches!(key, WinitKey::Named(NamedKey::ArrowUp)) {
                    -1
                } else {
                    1
                };
                let enabled = vec![true; menu.menu.items().len()];
                menu.menu.step(&enabled, delta);
                Some(true)
            }
            WinitKey::Named(NamedKey::Enter) => {
                let selected = menu.menu.hover.unwrap_or(0);
                Some(self.activate_file_link_menu_item(selected))
            }
            _ => Some(false),
        }
    }

    pub(crate) fn activate_file_link_menu_item(&mut self, index: usize) -> bool {
        let Some(menu) = self.file_link_menu.take() else {
            return false;
        };
        let Some(item) = menu.menu.items().get(index).copied() else {
            return true;
        };
        match item.action {
            FileLinkAction::OpenFile => self.open_local_file_in_koru(menu.path),
            FileLinkAction::OpenInDefaultApp => self.open_resolved_path(menu.path),
            FileLinkAction::OpenInTerminal => {
                self.open_terminal_request = Some(crate::OpenTerminal {
                    directory: menu.path,
                    program: String::new(),
                });
                true
            }
            FileLinkAction::Reveal => self.reveal_local_path(menu.path),
            FileLinkAction::CopyPath => {
                let address = menu.path.to_string_lossy().into_owned();
                let label = t(self.lang, Key::AiFileLinkPathCopied);
                self.copy_text_with_feedback(&address, label);
                true
            }
        }
    }
}

/// **The page's preview**, hung from the card at `card`: below it where
/// there is room, else above the link. Where it was drawn, or `None` for a
/// page that says nothing about itself.
#[allow(clippy::too_many_arguments)]
fn draw_page_preview(
    scene: &mut Scene,
    root: Affine,
    engine: &mut TextEngine,
    page: &PagePreview<'_>,
    card: Rect,
    anchor: Rect,
    bounds: Rect,
    pointer: (f32, f32),
) -> Option<Rect> {
    use koru_draw::scene;
    use koru_draw::theme::role;
    let preview = page.preview;
    if preview.title.is_none() && preview.description.is_none() && !page.has_image {
        return None;
    }
    let w = card
        .w
        .clamp(PANEL_MIN_W, PANEL_MAX_W)
        .min((bounds.w - 16.0).max(1.0));
    let inner = (w - PANEL_PAD * 2.0).max(1.0);
    let image_h = if page.has_image {
        (w * 0.52).min(180.0)
    } else {
        0.0
    };
    let site = engine.elided(&preview.site, role::meta(), inner);
    let site = engine.simple_layout(&site, role::meta());
    let title = preview
        .title
        .as_deref()
        .map(|title| engine.simple_layout_wrapped(title, role::row(), inner));
    let description = preview.description.as_deref().map(|text| {
        // Three lines' worth, about.
        let short: String = if text.chars().count() > 180 {
            let mut cut: String = text.chars().take(179).collect();
            cut.push('…');
            cut
        } else {
            text.to_owned()
        };
        engine.simple_layout_wrapped(&short, role::meta(), inner)
    });
    let mut h = image_h + PANEL_PAD + site.height();
    if let Some(title) = &title {
        h += 4.0 + title.height();
    }
    if let Some(description) = &description {
        h += 4.0 + description.height();
    }
    h += PANEL_PAD;
    let x = card
        .x
        .min(bounds.x + bounds.w - w - 8.0)
        .max(bounds.x + 8.0);
    let below = card.y + card.h + PANEL_GAP;
    let y = if below + h <= bounds.y + bounds.h - 8.0 {
        below
    } else {
        (card.y.min(anchor.y) - PANEL_GAP - h).max(bounds.y + 8.0)
    };
    let rect = Rect::new(x, y, w, h);
    let radius = 8.0;
    let _panel = scene::floating_panel_scope(
        scene,
        root,
        rect.x,
        rect.y,
        rect.w,
        rect.h,
        &scene::Panel::popover(radius),
    );
    if rect.contains(pointer.0, pointer.1) {
        scene::fill(
            scene,
            root,
            theme::p().hover_tint,
            &scene::rrect(rect.x, rect.y, rect.w, rect.h, radius),
        );
    }
    let mut top = rect.y;
    if page.has_image {
        let picture = Rect::new(rect.x, rect.y, rect.w, image_h);
        scene.push_clip_layer(
            vello::peniko::Fill::NonZero,
            root,
            &scene::rrect(picture.x, picture.y, picture.w, picture.h + radius, radius),
        );
        scene::fill(
            scene,
            root,
            theme::p().code_bg,
            &scene::rect(picture.x, picture.y, picture.w, picture.h),
        );
        if let Some(image) = page.image {
            crate::draw_image_covered(scene, root, image, picture);
        }
        scene.pop_layer();
        top += image_h;
    }
    top += PANEL_PAD;
    let left = rect.x + PANEL_PAD;
    scene::draw_layout(scene, root, &site, left, top, Some(theme::p().text_dim));
    top += site.height();
    if let Some(title) = &title {
        top += 4.0;
        scene::draw_layout(scene, root, title, left, top, Some(theme::p().text));
        top += title.height();
    }
    if let Some(description) = &description {
        top += 4.0;
        scene::draw_layout(
            scene,
            root,
            description,
            left,
            top,
            Some(theme::p().text_dim),
        );
    }
    Some(rect)
}

impl LinkCard {
    /// The page preview's rect, while it is drawn.
    #[cfg(test)]
    pub fn panel_rect(&self) -> Option<Rect> {
        self.hovered.as_ref()?.panel
    }
}

#[cfg(test)]
mod tests;
