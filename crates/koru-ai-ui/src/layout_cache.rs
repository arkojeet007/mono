// SPDX-License-Identifier: MPL-2.0

use std::collections::HashMap;

use koru_ai_core::{ChatRole, MessageBlockId, MessageId, MessageState, SourceLink};
use koru_draw::text::TextEngine;
use koru_draw::theme::{self, Brush};
use parley::Layout;

use super::{
    ImageSpec,
    attachments::Tile,
    sources::{self, SourcesLayout},
};

/// Vertical spacing between an external-agent sender header and the message
/// body inside an external-agent card.
pub(crate) const EXTERNAL_HEADER_GAP: f32 = 4.0;

pub(crate) struct MessageLayout {
    pub bot_prose: bool,
    /// Measured once so hover, drawing and transcript height agree.
    pub side_actions: bool,
    pub id: Option<MessageId>,
    pub top: f32,
    pub role: ChatRole,
    pub state: MessageState,
    pub markdown: String,
    pub display: String,
    /// Where `display` carries a link — a document chip in a message the
    /// person sent, drawn as its title (`crate::doc_links`).
    pub links: Vec<koru_markdown::LinkSpan>,
    pub wrap_width: f32,
    pub layout: Layout<Brush>,
    /// Display label for messages sent to a Bot by an outside MCP client
    /// (for example `"External · Claude Code"`). `None` for the user's own
    /// messages and Bot replies.
    pub external_sender_text: Option<String>,
    pub external_sender: Option<Layout<Brush>>,
    pub usage_text: Option<String>,
    pub usage: Option<Layout<Brush>>,
    pub sources: Option<SourcesLayout>,
    pub blocks: Vec<BlockLayout>,
    /// Pictures, files, and folders sent with a message, drawn as one-line
    /// pills under its text with widths measured during layout.
    pub attachments: Vec<Tile>,
    /// OS display scale (`>= 1.0`) used to size image previews without
    /// upscaling past 1:1 physical pixels on HiDPI displays.
    pub display_scale: f32,
}

impl MessageLayout {
    pub(crate) fn is_external_sender(&self) -> bool {
        self.external_sender_text.is_some()
    }

    pub(crate) fn user_images_height(&self) -> f32 {
        if self.role != ChatRole::User || self.attachments.is_empty() {
            return 0.0;
        }
        crate::attachments::sent_image_tiles(
            &self.attachments,
            self.wrap_width,
            !self.is_external_sender(),
            self.display_scale,
        )
        .1
    }

    pub(crate) fn has_user_bubble(&self) -> bool {
        self.role == ChatRole::User
            && (!self.display.trim().is_empty()
                || self.attachments.iter().any(|tile| !tile.is_image_preview())
                || self.is_external_sender())
    }

    pub(crate) fn user_bubble_offset(&self) -> f32 {
        let images = self.user_images_height();
        if images > 0.0 && self.has_user_bubble() {
            images + crate::attachments::IMAGE_BUBBLE_GAP
        } else {
            0.0
        }
    }

    pub(crate) fn external_header_height(&self) -> f32 {
        self.external_sender
            .as_ref()
            .map_or(0.0, |header| header.height() + EXTERNAL_HEADER_GAP)
    }

    pub(crate) fn text_top(&self, card_y: f32) -> f32 {
        card_y + self.padding_y() + self.external_header_height()
    }

    pub(crate) fn padding_x(&self) -> f32 {
        if self.folded_empty_answer() {
            0.0
        } else if self.bot_prose {
            crate::bot_presentation::PROSE_PAD
        } else {
            crate::message_padding_x(self.role)
        }
    }

    pub(crate) fn padding_y(&self) -> f32 {
        if self.folded_empty_answer() {
            0.0
        } else if self.bot_prose {
            crate::bot_presentation::PROSE_PAD_Y
        } else {
            crate::message_padding_y(self.role)
        }
    }

    pub(crate) fn folded_empty_answer(&self) -> bool {
        self.role == ChatRole::Assistant
            && self.state.is_terminal()
            && self.display.trim().is_empty()
            && self.blocks.is_empty()
            && self.attachments.is_empty()
    }
}

pub(crate) struct BlockLayout {
    pub id: MessageBlockId,
    pub markdown: String,
    pub working_folder: Option<String>,
    pub wrap_width: f32,
    pub text: String,
    pub layout: Layout<Brush>,
    pub links: Vec<koru_markdown::LinkSpan>,
    pub table: Option<koru_markdown::table::TableGrid>,
    pub image: Option<ImageSpec>,
    pub diagram: Option<crate::diagrams::Diagram>,
    /// A quote: set in and dim, with its bar drawn beside it — one bar down
    /// a run of quote blocks, through the gaps between them.
    pub quote: bool,
    /// A heading block: given 30% more margin before the next block.
    pub heading: bool,
    /// A fenced or indented code block, drawn inside a bordered `code_bg` panel
    /// with syntax colors.
    pub code: bool,
    /// A horizontal divider (`---`), drawn as a full-width thin rule.
    pub rule: bool,
}

/// How tall a reply's picture box is; the picture is fitted inside it. A
/// picture in a call's detail is never taller (`crate::tool_output::picture`).
pub(crate) const IMAGE_BOX_H: f32 = 260.0;

impl BlockLayout {
    pub fn diagram_drawn(&self) -> bool {
        self.diagram.as_ref().is_some_and(|d| d.prepared.is_some())
    }

    pub fn gap_after(&self) -> f32 {
        if self.heading {
            crate::HEADING_BLOCK_GAP
        } else {
            crate::BLOCK_GAP
        }
    }

    /// Inner offset from the block's top-left to its text layout's top-left.
    pub fn text_offset(&self) -> (f32, f32) {
        if self.code && !self.diagram_drawn() {
            (crate::CODE_BLOCK_PAD_X, crate::CODE_BLOCK_PAD_Y)
        } else {
            (0.0, 0.0)
        }
    }

    pub fn height(&self) -> f32 {
        if let Some((_, height)) = self.diagram.as_ref().and_then(|d| d.size(self.wrap_width)) {
            return height;
        }
        if self.image.is_some() {
            return IMAGE_BOX_H;
        }
        if self.rule {
            return crate::CHAT_RULE_HEIGHT;
        }
        if let Some(table) = &self.table {
            return table.height;
        }
        if self.code {
            return self.layout.height() + crate::CODE_BLOCK_PAD_Y * 2.0;
        }
        self.layout.height()
    }

    pub fn width(&self) -> f32 {
        if let Some((width, _)) = self.diagram.as_ref().and_then(|d| d.size(self.wrap_width)) {
            return width;
        }
        if self.image.is_some() {
            return 420.0;
        }
        if self.rule || self.code {
            return self.wrap_width;
        }
        self.table
            .as_ref()
            .map_or_else(|| self.layout.width(), |table| table.width)
    }

    /// The link under `(x, y)`, measured from the block's top-left — in its
    /// text, or in one of its table's cells (koru-ai D95). Both answer
    /// through `koru_markdown`, so no kind of block finds links its own way.
    pub fn link_at(&self, x: f32, y: f32) -> Option<koru_markdown::LinkHit<'_>> {
        if self.image.is_some() || self.diagram_drawn() || self.rule || self.code {
            return None;
        }
        match &self.table {
            Some(table) => koru_markdown::table::link_at(table, x, y),
            None => koru_markdown::link_at(&self.text, &self.layout, &self.links, x, y),
        }
    }
}

/// The byte of a layout's text under a point (`koru_markdown::byte_at`).
pub(crate) use koru_markdown::byte_at;

pub(crate) struct MessageInput {
    pub id: MessageId,
    pub role: ChatRole,
    pub state: MessageState,
    pub markdown: String,
    pub working_folder: Option<String>,
    pub display: String,
    pub links: Vec<koru_markdown::LinkSpan>,
    pub wrap_width: f32,
    pub external_sender_text: Option<String>,
    pub usage_text: Option<String>,
    pub sources: Vec<SourceLink>,
    pub blocks: Vec<(MessageBlockId, String)>,
    pub attachments: Vec<Tile>,
}

#[derive(Copy, Clone, Default, Debug, PartialEq, Eq)]
pub(crate) struct RebuildStats {
    pub messages_reused: usize,
    pub messages_laid_out: usize,
    pub blocks_reused: usize,
    pub blocks_laid_out: usize,
}

impl std::ops::AddAssign for RebuildStats {
    fn add_assign(&mut self, other: Self) {
        self.messages_reused += other.messages_reused;
        self.messages_laid_out += other.messages_laid_out;
        self.blocks_reused += other.blocks_reused;
        self.blocks_laid_out += other.blocks_laid_out;
    }
}

pub(crate) fn reconcile(
    engine: &mut TextEngine,
    old: Vec<MessageLayout>,
    inputs: Vec<MessageInput>,
    mut render: impl FnMut(&mut TextEngine, MessageBlockId, &str, f32) -> BlockLayout,
) -> (Vec<MessageLayout>, RebuildStats) {
    reconcile_with_faces(
        engine,
        old,
        inputs,
        |engine, id, markdown, _, width| render(engine, id, markdown, width),
        &HashMap::new(),
    )
}

pub(crate) fn reconcile_with_faces(
    engine: &mut TextEngine,
    old: Vec<MessageLayout>,
    inputs: Vec<MessageInput>,
    mut render: impl FnMut(&mut TextEngine, MessageBlockId, &str, Option<&str>, f32) -> BlockLayout,
    faces: &HashMap<uuid::Uuid, u8>,
) -> (Vec<MessageLayout>, RebuildStats) {
    let mut old = old
        .into_iter()
        .filter_map(|message| message.id.map(|id| (id, message)))
        .collect::<HashMap<_, _>>();
    let mut output = Vec::with_capacity(inputs.len());
    let mut stats = RebuildStats::default();
    for input in inputs {
        let prior = old.remove(&input.id);
        if prior
            .as_ref()
            .is_some_and(|message| reusable(message, &input))
        {
            let message = prior.unwrap();
            stats.messages_reused += 1;
            stats.blocks_reused += message.blocks.len();
            output.push(message);
            continue;
        }

        let mut prior_blocks = prior
            .map(|message| {
                message
                    .blocks
                    .into_iter()
                    .map(|block| (block.id, block))
                    .collect::<HashMap<_, _>>()
            })
            .unwrap_or_default();
        let mut blocks = Vec::with_capacity(input.blocks.len());
        for (id, markdown) in &input.blocks {
            if let Some(block) = prior_blocks.remove(id).filter(|block| {
                block.markdown == *markdown
                    && block.working_folder == input.working_folder
                    && (block.wrap_width - input.wrap_width).abs() <= 0.5
            }) {
                stats.blocks_reused += 1;
                blocks.push(block);
            } else {
                stats.blocks_laid_out += 1;
                blocks.push(render(
                    engine,
                    *id,
                    markdown,
                    input.working_folder.as_deref(),
                    input.wrap_width,
                ));
            }
        }
        stats.messages_laid_out += 1;
        let external_sender = input
            .external_sender_text
            .as_ref()
            .map(|text| engine.simple_layout_wrapped(text, theme::role::meta(), input.wrap_width));
        let usage = input
            .usage_text
            .as_ref()
            .map(|text| engine.simple_layout_wrapped(text, theme::role::hint(), input.wrap_width));
        let sources = sources::layout_sources(engine, &input.sources, input.wrap_width);
        // A streaming answer is drawn from its blocks; laying all of its
        // text out again on every delta is what the blocks spare.
        let layout = if input.state == MessageState::Pending && !input.blocks.is_empty() {
            crate::chat_text_layout(engine, "", input.wrap_width)
        } else {
            display_layout_with_faces(
                engine,
                &input.display,
                &input.links,
                input.wrap_width,
                faces,
            )
        };
        output.push(MessageLayout {
            bot_prose: false,
            side_actions: false,
            id: Some(input.id),
            top: 0.0,
            role: input.role,
            state: input.state,
            markdown: input.markdown,
            display: input.display.clone(),
            layout,
            links: input.links,
            wrap_width: input.wrap_width,
            external_sender_text: input.external_sender_text,
            external_sender,
            usage_text: input.usage_text,
            usage,
            sources,
            blocks,
            attachments: input.attachments,
            display_scale: 1.0,
        });
    }
    (output, stats)
}

/// A message's own text, wrapped, with any links in the link color — the
/// token a chip was sent as reads as the document's title
/// (`crate::doc_links::titled`).
pub(crate) fn display_layout_with_faces(
    engine: &mut TextEngine,
    display: &str,
    links: &[koru_markdown::LinkSpan],
    wrap_width: f32,
    faces: &HashMap<uuid::Uuid, u8>,
) -> Layout<Brush> {
    // A quote the person sent (D88) is drawn in the dim ink, so what they
    // quoted reads apart from what they said about it, with one bar down
    // the card's edge beside it (`crate::quote_pills::draw_quote_bars`).
    // Its lines keep their `│` marker in the text — every transform after
    // `quote_bars` finds them by it, and a copy still says what was quoted
    // — but the marker takes no room and no ink: the bar is drawn.
    let quoted = crate::quote_pills::quoted_lines(display);
    if links.is_empty() && quoted.is_empty() {
        return crate::chat_text_layout(engine, display, wrap_width);
    }
    let style = theme::role::ui();
    let marker = crate::quote_pills::QUOTE_BAR.trim_end().len();
    let ranges: Vec<koru_draw::text::RangeStyle> = quoted
        .into_iter()
        .flat_map(|range| {
            let bar_end = display[range.clone()]
                .strip_prefix(crate::quote_pills::QUOTE_BAR)
                .map_or(range.start + marker, |_| {
                    range.start + crate::quote_pills::QUOTE_BAR.len()
                });
            [
                koru_draw::text::RangeStyle {
                    range: range.start..bar_end,
                    color: None,
                    strikethrough: false,
                    hidden: true,
                },
                koru_draw::text::RangeStyle {
                    range: bar_end..range.end,
                    color: Some(theme::p().text_dim),
                    strikethrough: false,
                    hidden: false,
                },
            ]
        })
        .chain(links.iter().map(|link| koru_draw::text::RangeStyle {
            range: link.range.clone(),
            color: Some(match koru_link::parse(&link.url) {
                Ok(koru_link::KoruLink::Bot { bot, .. }) => {
                    let face = faces.get(&bot).copied().unwrap_or(0);
                    theme::p().accents[koru_draw::face::ROWS
                        [face as usize % koru_draw::face::ROWS.len()]
                    .accent as usize]
                        .ink
                }
                Ok(koru_link::KoruLink::Skill { .. } | koru_link::KoruLink::Command { .. }) => {
                    theme::p().document.fg
                }
                _ => theme::p().accent,
            }),
            strikethrough: false,
            hidden: false,
        }))
        .collect();
    engine.styled_layout_in(
        display,
        style.metrics,
        theme::chat_stack(),
        style.weight.value(),
        wrap_width,
        None,
        &ranges,
    )
}

fn reusable(message: &MessageLayout, input: &MessageInput) -> bool {
    message.id == Some(input.id)
        && message.role == input.role
        && message.state == input.state
        && message.markdown == input.markdown
        && message.display == input.display
        && (message.wrap_width - input.wrap_width).abs() <= 0.5
        && message.external_sender_text == input.external_sender_text
        && message.usage_text == input.usage_text
        && message
            .sources
            .as_ref()
            .map(|sources| sources.sources().cloned().collect::<Vec<_>>())
            .unwrap_or_default()
            == input.sources
        && message.attachments == input.attachments
        && message.blocks.len() == input.blocks.len()
        && message
            .blocks
            .iter()
            .zip(&input.blocks)
            .all(|(old, (id, markdown))| {
                old.id == *id
                    && old.markdown == *markdown
                    && old.working_folder == input.working_folder
                    && (old.wrap_width - input.wrap_width).abs() <= 0.5
            })
}

#[cfg(test)]
mod tests;
