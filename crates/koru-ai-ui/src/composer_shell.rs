// SPDX-License-Identifier: MPL-2.0

//! The composer's element layout. The editor is a mutable embedded document,
//! so its host paints at the rectangle resolved by this frame.

use std::cell::RefCell;

use koru_draw::el::{Action, El, Frame, FrameCx, Key, Length, Role, TextCache, boxed, col, row};
use koru_draw::geometry::Rect;
use koru_draw::text::TextEngine;
use koru_draw::theme::tokens::{Profile, Space};

use crate::{BUTTON_H, COMPOSER_PAD_TOP, COMPOSER_STACKED_TEXT_PAD_TOP, COMPOSER_TEXT_GAP};

const CONTROL_GAP: f32 = Space::S2.px(Profile::Desktop);

/// What sits on the right side of the composer's toolbar beside Send.
pub(crate) enum RightControls<'a> {
    /// Idle composer: Agent chip + optional round microphone button + Send.
    Idle { microphone: Option<&'a str> },
    /// Active dictation or model upgrade: no Agent chip; compact inline pill + Send.
    Pill { name: &'a str, width: f32 },
}

pub(crate) fn controls_width_for(right: &RightControls<'_>) -> f32 {
    match right {
        RightControls::Idle { microphone } => {
            BUTTON_H
                + BUTTON_H
                + CONTROL_GAP
                + BUTTON_H
                + if microphone.is_some() {
                    BUTTON_H + CONTROL_GAP
                } else {
                    0.0
                }
        }
        RightControls::Pill { width, .. } => BUTTON_H + *width + CONTROL_GAP + BUTTON_H,
    }
}

pub(crate) const PLUS: Key = Key::surface("KoruComposer", "add-context");
pub(crate) const REVIEW: Key = Key::surface("KoruComposer", "routine-review");
pub(crate) const SEND: Key = Key::surface("KoruComposer", "send");
pub(crate) const MICROPHONE: Key = Key::surface("KoruComposer", "microphone");

pub(crate) struct Shell {
    pub(crate) tree: El,
    pub(crate) frame: Frame,
}

impl Shell {
    pub(crate) fn review(&self) -> Option<Rect> {
        self.frame.rect_of("ComposerReview").filter(|r| r.w > 0.0)
    }
    pub(crate) fn model(&self) -> Rect {
        let slot = self.frame.rect_of("ComposerModelSlot").expect("model slot");
        Rect::new(
            slot.x,
            slot.y + (slot.h - BUTTON_H) * 0.5,
            BUTTON_H,
            BUTTON_H,
        )
    }
    pub(crate) fn text(&self) -> Rect {
        self.frame.rect_of("ComposerText").expect("composer text")
    }

    #[cfg(test)]
    pub(crate) fn toolbar(&self) -> Rect {
        self.frame
            .rect_of("ComposerToolbar")
            .expect("composer toolbar")
    }

    pub(crate) fn plus(&self) -> Rect {
        self.frame
            .rect_of("ComposerAddContext")
            .expect("composer plus")
    }

    pub(crate) fn send(&self) -> Rect {
        self.frame.rect_of("ComposerSend").expect("composer send")
    }

    pub(crate) fn microphone(&self) -> Option<Rect> {
        self.frame.rect_of("ComposerMicrophone")
    }
}

thread_local! {
    static LAYOUT: RefCell<Option<(TextEngine, TextCache)>> = const { RefCell::new(None) };
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn layout_with_controls(
    rect: Rect,
    band_height: f32,
    text_height: f32,
    inline: bool,
    plus_name: &str,
    send_name: &str,
    awaiting_model: bool,
    right: RightControls<'_>,
    review: Option<(&str, f32)>,
) -> Shell {
    let text_pad_top = if !inline && band_height == 0.0 {
        COMPOSER_STACKED_TEXT_PAD_TOP
    } else {
        COMPOSER_PAD_TOP
    };
    let text_region = text_pad_top + text_height + COMPOSER_TEXT_GAP;
    let model_w = match right {
        RightControls::Idle { .. } => BUTTON_H + 8.0,
        RightControls::Pill { .. } => 0.0,
    };
    let mut toolbar = row("ComposerToolbar")
        .h(Length::Runtime(
            if inline {
                text_region.max(BUTTON_H)
            } else {
                BUTTON_H
            },
            "composer row height",
        ))
        .items_center()
        .pad_x(Space::S3)
        .child(
            boxed("ComposerAddContext")
                .w(Length::Runtime(BUTTON_H, "action button height"))
                .h(Length::Runtime(BUTTON_H, "action button height"))
                .id(PLUS)
                .hit()
                .focusable()
                .action(Action::Click)
                .semantics(Role::Button)
                .name_text(plus_name),
        )
        .child(if let Some((name, width)) = review {
            boxed("ComposerReview")
                .w(Length::Runtime(width, "measured review count"))
                .h(Length::Runtime(BUTTON_H, "composer control height"))
                .id(REVIEW)
                .hit()
                .focusable()
                .action(Action::Click)
                .semantics(Role::Button)
                .name_text(name)
        } else {
            boxed("ComposerReview").w(Length::Runtime(0.0, "no review count"))
        })
        .child(if inline {
            boxed("ComposerText")
                .fill()
                .h(Length::Runtime(text_region, "editor lines and insets"))
        } else {
            boxed("ComposerFooterSlot")
                .fill()
                .h(Length::Runtime(BUTTON_H, "footer slot height"))
        })
        .child(
            boxed("ComposerModelSlot")
                .w(Length::Runtime(model_w, "model icon and gap"))
                .h(Length::Runtime(BUTTON_H, "model button height")),
        );
    match right {
        RightControls::Idle {
            microphone: Some(name),
        } => {
            toolbar = toolbar.child(
                boxed("ComposerMicrophone")
                    .w(Length::Runtime(BUTTON_H, "action button height"))
                    .h(Length::Runtime(BUTTON_H, "action button height"))
                    .id(MICROPHONE)
                    .disabled(awaiting_model)
                    .hit()
                    .action(Action::Click)
                    .semantics(Role::Button)
                    .name_text(name),
            );
            toolbar = toolbar.child(
                boxed("ComposerMicrophoneGap")
                    .w(Length::Runtime(Space::S2.px(Profile::Desktop), "send gap")),
            );
        }
        RightControls::Idle { microphone: None } => {}
        RightControls::Pill { name, width } => {
            toolbar = toolbar.child(
                boxed("ComposerMicrophone")
                    .w(Length::Runtime(width, "inline dictation pill"))
                    .h(Length::Runtime(BUTTON_H, "action button height"))
                    .id(MICROPHONE)
                    .hit()
                    .action(Action::Click)
                    .semantics(Role::Button)
                    .name_text(name),
            );
            toolbar = toolbar.child(
                boxed("ComposerMicrophoneGap")
                    .w(Length::Runtime(Space::S2.px(Profile::Desktop), "send gap")),
            );
        }
    }
    let send = boxed("ComposerSend")
        .w(Length::Runtime(BUTTON_H, "send action width"))
        .h(Length::Runtime(BUTTON_H, "action button height"))
        .id(SEND)
        .disabled(awaiting_model)
        .hit()
        .focusable()
        .action(Action::Click)
        .semantics(Role::Button)
        .name_text(send_name);
    toolbar = toolbar.child(send);
    let mut body = col("ComposerBox")
        .pad_top(if inline { Space::S1 } else { Space::S0 })
        .pad_bottom(if inline { Space::S1 } else { Space::S2 })
        .child(boxed("ComposerContextBand").h(Length::Runtime(band_height, "measured chip band")));
    if !inline {
        body = body.child(
            boxed("ComposerText").h(Length::Runtime(text_region, "editor lines and insets")),
        );
    }
    let tree = col("KoruComposer").child(body.child(toolbar));
    let frame = LAYOUT.with_borrow_mut(|slot| {
        let (engine, cache) = slot.get_or_insert_with(|| (TextEngine::new(), TextCache::default()));
        tree.layout(engine, cache, rect, FrameCx::root())
    });
    Shell { tree, frame }
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn layout_with_review(
    rect: Rect,
    band_height: f32,
    text_height: f32,
    inline: bool,
    plus_name: &str,
    send_name: &str,
    microphone_name: Option<&str>,
    review: Option<(&str, f32)>,
) -> Shell {
    layout_with_controls(
        rect,
        band_height,
        text_height,
        inline,
        plus_name,
        send_name,
        false,
        RightControls::Idle {
            microphone: microphone_name,
        },
        review,
    )
}

#[cfg(test)]
pub(crate) fn layout(
    rect: Rect,
    band_height: f32,
    text_height: f32,
    inline: bool,
    plus_name: &str,
    send_name: &str,
    microphone_name: Option<&str>,
) -> Shell {
    layout_with_review(
        rect,
        band_height,
        text_height,
        inline,
        plus_name,
        send_name,
        microphone_name,
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn review_count_shares_measured_hit_geometry_with_composer_controls() {
        for width in [320.0, 800.0] {
            let shell = layout_with_review(
                Rect::new(0.0, 0.0, width, 100.0),
                0.0,
                24.0,
                false,
                "Add",
                "Send",
                None,
                Some(("Needs you: 8", 58.0)),
            );
            let review = shell.review().unwrap();
            assert!(shell.plus().x + shell.plus().w <= review.x);
            assert!(review.x + review.w <= shell.model().x);
            assert_eq!(
                shell.frame.hit_at(review.x + 1.0, review.y + 1.0),
                Some(REVIEW)
            );
            assert!(shell.frame.diagnostics.is_empty());
        }
    }

    #[test]
    fn inline_text_and_controls_share_a_row_without_overlapping() {
        let shell = layout(
            Rect::new(0.0, 0.0, 800.0, 44.0),
            0.0,
            24.0,
            true,
            "Add context",
            "Send",
            Some("Dictate"),
        );
        let text = shell.text();
        assert!(shell.plus().x + shell.plus().w <= text.x);
        let text_center = text.y + COMPOSER_PAD_TOP + 12.0;
        for control in [
            shell.plus(),
            shell.model(),
            shell.microphone().unwrap(),
            shell.send(),
        ] {
            assert!((control.y + control.h * 0.5 - text_center).abs() < 0.01);
            assert!((control.y + control.h * 0.5 - 22.0).abs() < 0.01);
        }
        assert!(text.x + text.w <= shell.model().x);
        assert!(shell.model().x + shell.model().w <= shell.microphone().unwrap().x);
        assert_eq!(shell.microphone().unwrap().h, shell.send().h);
        assert!(shell.frame.rect_of("ComposerMicrophoneChoice").is_none());
        assert!(shell.frame.rect_of("ComposerModeChevron").is_none());
        assert!(shell.frame.rect_of("ComposerSplitButton").is_none());
        assert!(shell.frame.diagnostics.is_empty());
    }

    #[test]
    fn shell_parts_share_frame_geometry_and_ancestry() {
        let rect = Rect::new(10.0, 20.0, 360.0, 130.0);
        let shell = layout(rect, 46.0, 28.0, false, "Add context", "Send", None);
        assert!(
            shell.frame.diagnostics.is_empty(),
            "{:?}",
            shell.frame.diagnostics
        );
        assert_eq!(
            shell
                .frame
                .hit_at(shell.plus().x + 1.0, shell.plus().y + 1.0),
            Some(PLUS)
        );
        assert_eq!(
            shell
                .frame
                .hit_at(shell.send().x + 1.0, shell.send().y + 1.0),
            Some(SEND)
        );
        let text = shell.text();
        let toolbar = shell.toolbar();
        assert_eq!(text.y + text.h, toolbar.y);
        assert_eq!(
            shell.send().x + shell.send().w,
            rect.x + rect.w - crate::COMPOSER_PAD_X
        );
        let text_node = shell.frame.named("ComposerText").next().unwrap();
        let box_node = shell.frame.named("ComposerBox").next().unwrap();
        let mut parent = text_node.parent;
        assert_eq!(
            parent.map(|at| shell.frame.nodes[at].name),
            Some(box_node.name)
        );
        parent = shell.frame.nodes[parent.unwrap()].parent;
        assert_eq!(
            parent.map(|at| shell.frame.nodes[at].name),
            Some("KoruComposer")
        );
    }

    #[test]
    fn microphone_sits_directly_before_single_send_button() {
        let shell = layout(
            Rect::new(10.0, 20.0, 360.0, 130.0),
            0.0,
            74.0,
            false,
            "Add context",
            "Send",
            Some("Dictate"),
        );
        assert!(shell.frame.diagnostics.is_empty());
        let microphone = shell.microphone().unwrap();
        let send = shell.send();
        assert_eq!(send.w, BUTTON_H);
        assert_eq!(send.x - microphone.x - microphone.w, 8.0);
        assert_eq!(microphone.x - shell.model().x - shell.model().w, 8.0);
        assert_eq!(
            shell.frame.hit_at(microphone.x + 1.0, microphone.y + 1.0),
            Some(MICROPHONE)
        );
        assert!(shell.frame.rect_of("ComposerMicrophoneChoice").is_none());
        assert!(shell.frame.rect_of("ComposerModeChevron").is_none());
        assert!(shell.frame.rect_of("ComposerSplitButton").is_none());
    }
}
