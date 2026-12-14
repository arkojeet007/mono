// SPDX-License-Identifier: MPL-2.0

//! Read-only returned words, measured once with the transcript's Markdown
//! renderer. The element column owns the sender, blocks and continuation link.
use super::*;
use koru_draw::el::{
    El, ElState, Frame, FrameCx, Key as ElKey, Leaf, Length, Role, col, leaf, text,
};
use koru_draw::theme::{Profile, Space, roles};
use std::rc::Rc;

pub(super) struct Reply {
    pub target: exchange::Target,
    pub preview: koru_ai_core::bots::BotReplyPreview,
    pub blocks: Vec<Rc<BlockLayout>>,
}

impl Reply {
    pub fn new(target: exchange::Target, preview: koru_ai_core::bots::BotReplyPreview) -> Self {
        Self {
            target,
            preview,
            blocks: Vec::new(),
        }
    }
    pub fn key(&self) -> ElKey {
        ElKey::model(self.preview.message.as_uuid().as_u128(), "exchange-reply")
    }
    fn block_key(&self, ordinal: usize) -> ElKey {
        ElKey::model(
            self.preview
                .message
                .as_uuid()
                .as_u128()
                .wrapping_add(ordinal as u128),
            "exchange-reply-block",
        )
    }
}

pub(super) fn prepare(
    row: &mut Row,
    engine: &mut TextEngine,
    width: f32,
    previews: Option<&std::collections::HashMap<String, crate::ImageLoad>>,
) {
    let width = (width - Space::S3.px(Profile::Desktop) * 2.0).max(1.0);
    for reply in &mut row.replies {
        reply.blocks = koru_ai_core::cut_markdown(&reply.preview.markdown)
            .into_iter()
            .map(|part| {
                let markdown = if let Some(images) = previews {
                    crate::link_preview::for_display(&part.markdown, images)
                } else {
                    std::borrow::Cow::Borrowed(part.markdown.as_str())
                };
                let mut block =
                    render_chat_block(engine, MessageBlockId::new(), markdown.as_ref(), width);
                // The preview does not initiate image loads. Its alt text remains
                // readable; the exact full message is available in the thread.
                block.image = None;
                Rc::new(block)
            })
            .collect();
    }
}

pub(super) fn tree(
    reply: &Reply,
    engine: &mut TextEngine,
    faces: &HashMap<Uuid, u8>,
    width: f32,
    label: &str,
    links: &crate::CardLinkPaint,
) -> El {
    let available = (width - Space::S3.px(Profile::Desktop) * 2.0).max(1.0);
    let identity = chip::BotChip::bounded(
        engine,
        faces.get(&reply.target.bot.as_uuid()).copied().unwrap_or(0),
        &reply.target.name,
        available,
    );
    let size = identity.measure(None).0.min(available);
    let mut tree = col("Bot reply")
        .pad_x(Space::S3)
        .pad_y(Space::S2)
        .gap(Space::S2)
        .child(
            leaf("Reply sender", identity)
                .semantic()
                .id(reply.key())
                .w(Length::Runtime(size, "measured reply sender"))
                .hit()
                .focusable()
                .action(koru_draw::el::Action::Click)
                .semantics(Role::Button)
                .name_text(&reply.target.name)
                .states(&THREAD_STATES),
        );
    for (ordinal, block) in reply.blocks.iter().enumerate() {
        tree = tree.child(
            leaf(
                "Reply paragraph",
                Paragraph {
                    block: Rc::clone(block),
                    links: links.clone(),
                },
            )
            .semantic()
            .id(reply.block_key(ordinal))
            .name_text(&block.text),
        );
    }
    if reply.preview.truncated && !label.is_empty() {
        tree = tree.child(
            text(label)
                .role(roles::META)
                .id(ElKey::model(
                    reply.preview.message.as_uuid().as_u128(),
                    "exchange-reply-more",
                ))
                .hit()
                .focusable()
                .action(koru_draw::el::Action::Click)
                .semantics(Role::Button)
                .states(&THREAD_STATES),
        );
    }
    tree
}

pub(super) fn conversation_link_at(
    row: &Row,
    frame: &Frame,
    x: f32,
    y: f32,
) -> Option<crate::link_card::ConversationLink> {
    for reply in &row.replies {
        for (ordinal, block) in reply.blocks.iter().enumerate() {
            let at = frame.node(reply.block_key(ordinal))?.rect;
            if at.contains(x, y)
                && let Some(hit) = block.link_at(x - at.x, y - at.y)
            {
                return Some(crate::link_card::ConversationLink::from_hit(
                    &hit,
                    (at.x, at.y),
                    (x, y),
                ));
            }
        }
    }
    None
}

pub(super) fn link_at(row: &Row, frame: &Frame, x: f32, y: f32) -> Option<String> {
    conversation_link_at(row, frame, x, y).map(|link| link.url)
}

pub(super) fn target_at<'a>(
    row: &'a Row,
    frame: &Frame,
    x: f32,
    y: f32,
) -> Option<&'a exchange::Target> {
    let hit = frame.hit_at(x, y)?;
    row.replies
        .iter()
        .find(|reply| {
            hit == reply.key()
                || hit
                    == ElKey::model(
                        reply.preview.message.as_uuid().as_u128(),
                        "exchange-reply-more",
                    )
        })
        .map(|reply| &reply.target)
}

struct Paragraph {
    block: Rc<BlockLayout>,
    links: crate::CardLinkPaint,
}
impl Leaf for Paragraph {
    fn measure(&self, _: Option<f32>) -> (f32, f32) {
        (0.0, self.block.height())
    }
    fn paint(
        &self,
        canvas: &mut Scene,
        root: Affine,
        _: &mut TextEngine,
        at: Rect,
        _: &FrameCx,
        _: ElState,
    ) {
        if let Some(table) = &self.block.table {
            koru_markdown::table::draw_grid_styled(
                canvas,
                root,
                table,
                at.x,
                at.y,
                0.0,
                None,
                koru_markdown::table::TableStyle::HorizontalRules,
            );
            crate::draw_block_link_hover_underline(
                canvas,
                root,
                &self.block,
                at.x,
                at.y,
                self.links.pointer,
            );
        } else if self.block.rule {
            crate::draw_chat_rule(
                canvas,
                root,
                at.x,
                at.y,
                self.block.wrap_width,
                self.block.height(),
            );
        } else if self.block.code {
            crate::draw_code_panel(
                canvas,
                root,
                at.x,
                at.y,
                self.block.wrap_width,
                self.block.height(),
            );
            let (dx, dy) = self.block.text_offset();
            scene::draw_layout(canvas, root, &self.block.layout, at.x + dx, at.y + dy, None);
        } else {
            scene::draw_layout(
                canvas,
                root,
                &self.block.layout,
                at.x,
                at.y,
                Some(if self.block.quote {
                    theme::p().text_dim
                } else {
                    theme::p().text
                }),
            );
            crate::draw_block_link_hover_underline(
                canvas,
                root,
                &self.block,
                at.x,
                at.y,
                self.links.pointer,
            );
            if self.links.link_previews {
                crate::draw_link_icons_with(canvas, root, &self.block, at.x, at.y, |url| {
                    self.links
                        .icons
                        .get(url)
                        .cloned()
                        .unwrap_or(crate::IconSlot::Hidden)
                });
            }
        }
    }
}
