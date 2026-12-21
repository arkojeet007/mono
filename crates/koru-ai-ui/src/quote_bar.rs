// SPDX-License-Identifier: MPL-2.0

//! **The reply and forward bar** (2026-11-30: "We need a forward message
//! and reply message"): at the top of the composer's box, the message being
//! replied to or forwarded in one line, its arrow before it and × after.
//!
//! Approved: a bar above the input, sent as a quote — a reply's opening
//! words, a forward's whole message. **At send the bar becomes the message's
//! first quote** ([`ChatSurface::fold_quoted_into_composer`]): the same quote
//! chip *Add to chat* makes, so it travels as a Markdown blockquote, shows
//! with the quote bar on the person's card, and survives a queued send,
//! which keeps the composer's document.

use koru_draw::geometry::Rect;
use koru_draw::{icons, scene, theme, theme::role};
use vello::Scene;
use vello::kurbo::Affine;

use crate::{COMPOSER_PAD_TOP, COMPOSER_PAD_X, ChatSurface, QuoteKind, Quoted};

/// The bar's height, and its glyphs' size and inset.
pub(crate) const QUOTE_H: f32 = 30.0;
const ICON: f32 = 14.0;
const INSET: f32 = 10.0;
const CLOSE: f32 = 22.0;

impl ChatSurface {
    /// The bar for the chat on screen, if any.
    pub(crate) fn quoted_here(&self) -> Option<&Quoted> {
        let quoted = self.quoted.as_ref()?;
        let here = self.current_chat_id();
        (quoted.chat.is_none() || quoted.chat == here).then_some(quoted)
    }

    /// How much of the composer's top the bar takes.
    pub(crate) fn quote_band(&self) -> f32 {
        if self.quoted_here().is_some() {
            COMPOSER_PAD_TOP + QUOTE_H
        } else {
            0.0
        }
    }

    /// The bar's rect inside a composer box at `composer`.
    pub(crate) fn quote_bar_rect(composer: Rect) -> Rect {
        Rect::new(
            composer.x + COMPOSER_PAD_X,
            composer.y + COMPOSER_PAD_TOP,
            (composer.w - COMPOSER_PAD_X * 2.0).max(1.0),
            QUOTE_H,
        )
    }

    fn quote_close_rect(bar: Rect) -> Rect {
        Rect::new(
            bar.x + bar.w - CLOSE - (QUOTE_H - CLOSE) * 0.5,
            bar.y + (QUOTE_H - CLOSE) * 0.5,
            CLOSE,
            CLOSE,
        )
    }

    /// **The bar becomes the message's first quote**, and goes: what a send
    /// or a queue does before it reads the composer.
    pub(crate) fn fold_quoted_into_composer(&mut self) {
        let Some(quoted) = self.quoted_here().cloned() else {
            return;
        };
        self.quoted = None;
        let passage = quoted.passage();
        if passage.is_empty() {
            return;
        }
        self.composer.caret_to_start();
        self.composer.insert_quote(&passage);
    }

    /// A press on the bar: × lets it go; anywhere else on it is the bar's.
    pub(crate) fn quote_bar_mouse_down(&mut self, x: f32, y: f32) -> Option<bool> {
        self.quoted_here()?;
        let bar = Self::quote_bar_rect(self.composer_hit_rect);
        if !bar.contains(x, y) {
            return None;
        }
        if Self::quote_close_rect(bar).contains(x, y) {
            self.quoted = None;
        }
        Some(true)
    }

    /// Draw the bar inside the composer's box at `composer`.
    pub(crate) fn draw_quote_bar(&mut self, canvas: &mut Scene, root: Affine, composer: Rect) {
        let Some(quoted) = self.quoted_here().cloned() else {
            return;
        };
        let p = theme::p();
        let bar = Self::quote_bar_rect(composer);
        let _bar = koru_draw::inspect::scope(
            "Reply bar",
            "part",
            root,
            scene::rect(bar.x, bar.y, bar.w, bar.h),
            |r| {
                r.property(
                    "kind",
                    match quoted.kind {
                        QuoteKind::Reply => "reply",
                        QuoteKind::Forward => "forward",
                    },
                    "view state",
                );
            },
        );
        let shape = scene::rrect(bar.x, bar.y, bar.w, bar.h, 8.0);
        scene::fill(canvas, root, p.status_bg, &shape);
        scene::stroke(canvas, root, p.panel_border, theme::BORDER_W, &shape);
        let glyph = self.engine.icon_layout(
            match quoted.kind {
                QuoteKind::Reply => icons::REPLY,
                QuoteKind::Forward => icons::FORWARD,
            },
            ICON,
        );
        let icon_box = Rect::new(bar.x + INSET, bar.y, ICON, bar.h);
        let (ix, iy) = scene::centre_in(&glyph, icon_box);
        scene::draw_layout(canvas, root, &glyph, ix, iy, Some(p.text_dim));
        let close = Self::quote_close_rect(bar);
        let text_x = bar.x + INSET + ICON + 8.0;
        let text_w = (close.x - 8.0 - text_x).max(1.0);
        let untitled = koru_i18n::t(self.lang, koru_i18n::Key::AiDocumentLinkUntitled);
        let unnamed = koru_i18n::t(self.lang, koru_i18n::Key::BotsMentionKind);
        let (line, _) = crate::doc_links::titled(
            &crate::doc_links::mentions_named(&quoted.line(), &self.mention_names, unnamed),
            &self.document_titles,
            untitled,
        );
        let words = self.engine.elided(&line, role::meta(), text_w);
        let layout = self.engine.simple_layout(&words, role::meta());
        let (_, ty) = scene::centre_in(&layout, bar);
        scene::draw_layout(canvas, root, &layout, text_x, ty, Some(p.text_dim));
        let hovered = close.contains(self.pointer.0, self.pointer.1);
        if hovered {
            scene::fill(
                canvas,
                root,
                p.hover_tint,
                &scene::rrect(close.x, close.y, close.w, close.h, 6.0),
            );
        }
        let x = self.engine.icon_layout(icons::WINDOW_CLOSE, 12.0);
        let (cx, cy) = scene::centre_in(&x, close);
        scene::draw_layout(
            canvas,
            root,
            &x,
            cx,
            cy,
            Some(if hovered { p.text } else { p.text_dim }),
        );
    }
}
