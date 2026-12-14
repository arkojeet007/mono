// SPDX-License-Identifier: MPL-2.0

//! The dialog owns a temporary selection. Only Use avatar touches the General draft.
use super::*;

const WIDTH: Metric = Metric::new("BOT_AVATAR_DIALOG_WIDTH", 492.);
const HEIGHT: Metric = Metric::new("BOT_AVATAR_DIALOG_HEIGHT", 536.);
fn style_key(page: u8) -> Key {
    Key::model(page.into(), "avatar-style")
}

impl BotView {
    pub(super) fn show_avatar(&mut self) -> bool {
        if self.settings.general_pending() {
            return false;
        }
        let face = self.settings.avatar_shown();
        self.avatar_dialog = Some(AvatarDialog {
            face,
            set: face / new_bot::SET,
            styles: false,
            previous_scroll: self.scroll,
        });
        self.scroll = 0.;
        self.focus = Some(identity_face_key(face));
        self.reveal_focus();
        true
    }
    pub(in crate::bots::view::region) fn dismiss_avatar(&mut self, apply: bool) -> bool {
        let Some(dialog) = self.avatar_dialog.take() else {
            return false;
        };
        if apply {
            self.settings.edit_avatar(dialog.face);
        }
        self.scroll = dialog.previous_scroll;
        self.focus = Some(CHANGE_AVATAR);
        self.hot = None;
        true
    }
    pub(super) fn avatar_action(&self, key: Key) -> bool {
        [
            CANCEL,
            USE_AVATAR,
            new_bot::CLOSE,
            new_bot::STYLE,
            new_bot::OTHERS,
            new_bot::PREVIOUS_FACES,
            new_bot::CREDIT,
        ]
        .contains(&key)
            || key.part == "avatar-style"
    }
    pub(super) fn act_avatar(&mut self, key: Key) -> bool {
        let Some(dialog) = self.avatar_dialog.as_mut() else {
            return false;
        };
        if key == new_bot::CLOSE || key == CANCEL || key == USE_AVATAR {
            return self.dismiss_avatar(key == USE_AVATAR);
        }
        if key == new_bot::CREDIT {
            if let Err(error) = koru_editor::browser::open(new_bot::DICEBEAR_URL) {
                tracing::warn!(target:"koru::bots","avatar credit: {error}");
            }
            return true;
        }
        if key == new_bot::STYLE {
            dialog.styles = !dialog.styles;
        } else if key == new_bot::OTHERS || key == new_bot::PREVIOUS_FACES {
            let delta = if key == new_bot::OTHERS {
                1
            } else {
                new_bot::PAGES - 1
            };
            dialog.set = (dialog.set + delta) % new_bot::PAGES;
            dialog.styles = false;
        } else if let Some((_, page)) = new_bot::style_pages()
            .into_iter()
            .find(|(_, page)| style_key(*page) == key)
        {
            dialog.set = page;
            dialog.styles = false;
        } else {
            return false;
        }
        self.scroll = 0.;
        self.focus = Some(if key.part == "avatar-style" {
            new_bot::STYLE
        } else {
            key
        });
        self.reveal_focus();
        true
    }

    pub(super) fn avatar_page(&self, engine: &mut TextEngine, dialog: &AvatarDialog) -> El {
        let name = self.settings.name_shown();
        let title = row("Avatar dialog title")
            .items_center()
            .child(heading(self.words(Words::BotsChangeAvatar)).fill())
            .child(icon_action(
                "Close",
                new_bot::CLOSE,
                icons::WINDOW_CLOSE,
                self.words(Words::BotsNewBotClose),
                false,
            ));
        let styles = new_bot::style_pages();
        let current = new_bot::style_of_page(dialog.set);
        let style = row("Avatar styles")
            .items_center()
            .gap(Space::S2)
            .child(spacer())
            .child(icon_action(
                "Previous style",
                new_bot::PREVIOUS_FACES,
                icons::CARET_LEFT,
                self.words(Words::BotsNewBotPreviousStyle),
                false,
            ))
            .child(
                leaf(
                    "Style",
                    DropdownLeaf {
                        label: styles[current].0.into(),
                        width: koru_ui::Dropdown::new(styles[current].0).width(engine),
                        open: dialog.styles,
                        focused: self.focus == Some(new_bot::STYLE),
                    },
                )
                .semantic()
                .id(new_bot::STYLE)
                .hit()
                .focusable()
                .semantics(Role::Button)
                .name_text(styles[current].0),
            )
            .child(icon_action(
                "Next style",
                new_bot::OTHERS,
                icons::CARET_RIGHT,
                self.words(Words::BotsNewBotNextStyle),
                false,
            ))
            .child(spacer());
        let mut body = col("Avatar choices").gap(Space::S4).pad_y(Space::S3);
        if dialog.styles {
            body = body.child(style);
            for (index, (label, set)) in styles.into_iter().enumerate() {
                body = body.child(
                    row("Style option")
                        .gap(Space::S2)
                        .items_center()
                        .id(style_key(set))
                        .hit()
                        .focusable()
                        .selected(index == current)
                        .semantics(Role::Button)
                        .name_text(label)
                        .states(&AVATAR_STATES)
                        .child(
                            leaf(
                                "Style preview",
                                faces::FaceLeaf::still(set * new_bot::SET, name, SWATCH),
                            )
                            .decorative(),
                        )
                        .child(control_label(label.into())),
                );
            }
        } else {
            body = body
                .child(
                    row("Avatar preview")
                        .child(spacer())
                        .child(
                            leaf(
                                "Preview",
                                faces::FaceLeaf::still(dialog.face, name, faces::PREVIEW_FACE),
                            )
                            .decorative(),
                        )
                        .child(spacer()),
                )
                .child(
                    row("Bot name")
                        .child(spacer())
                        .child(
                            text(name.to_owned())
                                .named("Name")
                                .role(roles::UI)
                                .truncate(),
                        )
                        .child(spacer()),
                )
                .child(style);
            let columns = if self.size.0 >= 410. {
                6
            } else if self.size.0 >= 300. {
                4
            } else {
                3
            };
            let mut grid = col("Avatar grid")
                .id(IDENTITY_FACES)
                .gap(Space::S3)
                .semantics(Role::Group)
                .name(Words::BotsNewBotAvatar);
            for y in 0..new_bot::SET / columns {
                let mut tiles = row("Faces").gap(Space::S1);
                for x in 0..columns {
                    let face = dialog.set * new_bot::SET + y * columns + x;
                    tiles = tiles.child(
                        leaf(
                            "Avatar",
                            new_bot::TileLeaf {
                                face,
                                name: name.into(),
                                pose: koru_draw::face::FacePose::STILL,
                                side: faces::TILE,
                            },
                        )
                        .semantic()
                        .fill()
                        .id(identity_face_key(face))
                        .selected(face == dialog.face)
                        .hit()
                        .focusable()
                        .semantics(Role::Button)
                        .name_text(fill(
                            t(self.lang, Words::BotsNewBotFace),
                            &[&(face + 1).to_string()],
                        )),
                    );
                }
                grid = grid.child(tiles);
            }
            body = body.child(grid).child(
                row("Avatar attribution")
                    .child(spacer())
                    .child(self.button(
                        engine,
                        "DiceBear",
                        new_bot::CREDIT,
                        format!("{} DiceBear", self.words(Words::BotsNewBotAvatarsBy)),
                        ActionStyle::Ghost,
                        false,
                    ))
                    .child(spacer()),
            );
        }
        let actions = row("Avatar actions")
            .gap(Space::S2)
            .items_center()
            .child(spacer())
            .child(self.button(
                engine,
                "Cancel",
                CANCEL,
                self.words(Words::BotsDialogCancel),
                ActionStyle::Secondary,
                false,
            ))
            .child(self.button(
                engine,
                "Use avatar",
                USE_AVATAR,
                self.words(Words::BotsUseAvatar),
                ActionStyle::Primary,
                false,
            ));
        let panel = col("Change avatar")
            .id(AVATAR_PANEL)
            .fill()
            .max_w(WIDTH)
            .max_h(HEIGHT)
            .pad(Space::S5)
            .gap(Space::S3)
            .semantics(Role::Group)
            .name(Words::BotsChangeAvatar)
            .child(title)
            .child(
                scroll_y("Available avatars")
                    .id(SETTINGS)
                    .offset(self.scroll)
                    .scrollbar()
                    .fill()
                    .child(body),
            )
            .child(divider(Line::Divider))
            .child(actions);
        col("Avatar overlay")
            .id(PAGE)
            .fill()
            .pad(Space::S2)
            .child(spacer().fill_weight(MARGIN_WEIGHT))
            .child(
                row("Avatar center")
                    .fill()
                    .max_h(HEIGHT)
                    .child(spacer().fill_weight(MARGIN_WEIGHT))
                    .child(panel)
                    .child(spacer().fill_weight(MARGIN_WEIGHT)),
            )
            .child(spacer().fill_weight(MARGIN_WEIGHT))
    }
}
