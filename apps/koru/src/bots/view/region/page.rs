// SPDX-License-Identifier: MPL-2.0

//! Desktop settings. Only the active page owns hit targets. Its footer stays
//! outside the scroll viewport, and each page keeps its own revisioned draft.
use super::super::{
    controls::{DropdownLeaf, IconLeaf},
    library, new_bot,
};
use super::*;
use crate::bots::faces;
use koru_draw::el::{divider, icon};
use koru_draw::icons;
use koru_draw::theme::{FontWeight, IconSize, Line};
use koru_i18n::fill;

mod avatar;

pub(crate) const PAGE: Key = Key::surface(SURFACE, "settings-page");
pub(crate) const GENERAL: Key = Key::surface(SURFACE, "settings-general");
pub(crate) const LIBRARY: Key = Key::surface(SURFACE, "settings-library");
pub(crate) const ACCESS: Key = Key::surface(SURFACE, "settings-access");
pub(crate) const DISCARD: Key = Key::surface(SURFACE, "settings-discard");
pub(crate) const CHANGE_AVATAR: Key = Key::surface(SURFACE, "change-avatar");
pub(crate) const AVATAR_PANEL: Key = Key::surface(SURFACE, "avatar-panel");
pub(crate) const USE_AVATAR: Key = Key::surface(SURFACE, "use-avatar");
const MANAGE: Key = Key::surface(SURFACE, "manage-providers");
const COPY: Key = Key::surface(SURFACE, "copy-folder-path");
const CANCEL: Key = Key::surface(SURFACE, "cancel-avatar");
const NAME_WIDTH: Metric = Metric::new("BOT_NAME_WIDTH", 240.);
const DEVICE_WIDTH: Metric = Metric::new("BOT_DEVICE_WIDTH", 274.);
const PREVIEW: Metric = Metric::new("BOT_SETTINGS_AVATAR", 88.);
const SWATCH: Metric = Metric::new("BOT_SETTINGS_SWATCH", 32.);

struct TabIndicator(bool);
impl koru_draw::el::Leaf for TabIndicator {
    fn measure(&self, _width: Option<f32>) -> (f32, f32) {
        (0., koru_draw::theme::BORDER_W as f32 * 2.)
    }
    fn paint(
        &self,
        scene: &mut vello::Scene,
        root: vello::kurbo::Affine,
        _engine: &mut TextEngine,
        at: Rect,
        cx: &koru_draw::el::FrameCx,
        _state: koru_draw::el::ElState,
    ) {
        if self.0 {
            use koru_draw::scene;
            scene::fill(
                scene,
                root,
                Ink::Primary.of(cx.palette()),
                &scene::rect(at.x, at.y, at.w, at.h),
            );
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Page {
    General,
    Library,
    Access,
}

pub(crate) struct AvatarDialog {
    pub(super) face: u8,
    set: u8,
    pub(super) styles: bool,
    previous_scroll: f32,
}

const TABS: [(Page, Key, Words, char); 3] = [
    (
        Page::General,
        GENERAL,
        Words::BotsSettingsGeneral,
        icons::FADERS,
    ),
    (Page::Library, LIBRARY, Words::BotsLibrary, icons::FILES),
    (Page::Access, ACCESS, Words::BotsAccess, icons::KEY),
];

pub(in crate::bots::view) fn heading(words: String) -> El {
    text(words)
        .named("Settings section title")
        .role(roles::POPOVER_HEADING)
        .weight(FontWeight::SemiBold)
        .wrap()
}
fn control_label(words: String) -> El {
    text(words)
        .named("Settings field label")
        .role(roles::ROW)
        .weight(FontWeight::Medium)
        .wrap()
}
fn lead(glyph: char) -> Option<Lead> {
    Some(Lead {
        glyph,
        ink: Ink::Primary,
        label: None,
    })
}
fn measure(content: El) -> El {
    row("Bot settings measure")
        .child(spacer().fill_weight(MARGIN_WEIGHT))
        .child(content.fill().max_w(SETTINGS_W).pad_x(alias::NAV_PAD))
        .child(spacer().fill_weight(MARGIN_WEIGHT))
}
fn section(key: Key, label: Words) -> El {
    col("Bot settings section")
        .id(key)
        .gap(Space::S3)
        .semantics(Role::Group)
        .name(label)
}
impl BotView {
    pub(crate) fn take_manage_providers(&mut self) -> bool {
        std::mem::take(&mut self.manage_providers)
    }

    pub(super) fn page_action(&self, key: Key) -> bool {
        TABS.iter().any(|(_, k, _, _)| *k == key)
            || [DISCARD, CHANGE_AVATAR, MANAGE, COPY, new_bot::JOIN_WAITLIST].contains(&key)
            || (new_bot::CLOUD_AVAILABLE && key == new_bot::CLOUD && !self.cloud_placed)
            || (self.avatar_dialog.is_some() && self.avatar_action(key))
    }

    pub(super) fn fixed_control(&self, key: Key) -> bool {
        [
            DISCARD,
            SAVE_NAME,
            SAVE_ACCESS,
            SAVE_MODEL,
            library::SAVE,
            library::DISCARD,
        ]
        .contains(&key)
    }

    pub(super) fn perform_page_action(&mut self, key: Key) -> bool {
        if self.avatar_dialog.is_some() {
            return self.act_avatar(key);
        }
        if let Some(&(page, _, _, _)) = TABS.iter().find(|(_, k, _, _)| *k == key) {
            self.blur_fields();
            self.settings_page = page;
            self.scroll = 0.;
            self.hot_segment = None;
            self.focus = Some(key);
            return true;
        }
        if key == DISCARD {
            match self.settings_page {
                Page::General => {
                    self.settings.discard_general();
                    self.sync_name_field();
                }
                Page::Access => self.settings.discard_access(),
                Page::Library => return false,
            }
            self.focus = Some(self.tab_key());
        } else if key == CHANGE_AVATAR {
            return self.show_avatar();
        } else if key == COPY {
            let Some(bot) = self.settings.bot() else {
                return false;
            };
            koru_editor::clipboard::put_system_text(&bot.config.working_folder);
        } else if key == MANAGE {
            self.manage_providers = true;
        } else if key == new_bot::CLOUD && new_bot::CLOUD_AVAILABLE && !self.cloud_placed {
            #[cfg(all(windows, feature = "cloud-bot-preview"))]
            {
                self.request_cloud_move = true;
            }
        } else if key == new_bot::JOIN_WAITLIST {
            if let Err(error) = koru_editor::browser::open(new_bot::WAITLIST_URL) {
                tracing::warn!(target:"koru::bots","waitlist link: {error}");
            }
        } else {
            return false;
        }
        true
    }

    fn tab_key(&self) -> Key {
        match self.settings_page {
            Page::General => GENERAL,
            Page::Access => ACCESS,
            Page::Library => LIBRARY,
        }
    }

    fn dirty(&self, page: Page) -> bool {
        match page {
            Page::General => self.settings.general_dirty(),
            Page::Access => self.settings.access_edited(),
            Page::Library => self.library.dirty() || self.library.retrying(),
        }
    }

    fn tabs(&self) -> El {
        let compact = self.size.0 < 460.;
        let mut tabs = row("Settings tabs").gap(if compact { Space::S1 } else { Space::S5 });
        for (page, key, words, glyph) in TABS {
            let selected = self.settings_page == page;
            let ink = if selected || self.hot == Some(key) {
                Ink::Primary
            } else {
                Ink::Secondary
            };
            let mut label = self.words(words);
            if !selected && self.dirty(page) {
                label.push_str(" •");
            }
            let mut body = row("Settings tab label")
                .items_center()
                .gap(Space::S1_5)
                .pad_y(Space::S3);
            if !compact {
                body = body.child(icon(glyph, IconSize::S).decorative().ink(ink));
            }
            let body = body.child(
                text(label.clone())
                    .named("Section")
                    .role(roles::UI)
                    .ink(ink)
                    .weight(if selected {
                        FontWeight::SemiBold
                    } else {
                        FontWeight::Medium
                    })
                    .truncate(),
            );
            let mut item = col("Settings tab")
                .id(key)
                .hit()
                .focusable()
                .semantics(Role::Button)
                .name_text(label)
                .selected(selected)
                .states(&super::super::actions::ICON_STATES)
                .child(body)
                .child(leaf("Active tab underline", TabIndicator(selected)).decorative());
            if compact {
                item = item.fill();
            }
            tabs = tabs.child(item);
        }
        if compact { tabs } else { tabs.child(spacer()) }
    }

    fn page_header(&self, engine: &mut TextEngine) -> El {
        let bot = self.settings.bot();
        let back = bot.map_or_else(
            || self.words(Words::Back),
            |b| fill(t(self.lang, Words::BotsSettingsBack), &[&b.config.name]),
        );
        let back = self.button_led(
            engine,
            "Back from Bot settings",
            SETTINGS_BUTTON,
            back,
            ActionStyle::Ghost,
            false,
            lead(if self.lang.is_rtl() {
                icons::ARROW_RIGHT
            } else {
                icons::ARROW_LEFT
            }),
        );
        let title = text(self.words(Words::BotsSettingsTitle))
            .named("Bot settings title")
            .role(roles::PAGE_TITLE)
            .wrap();
        let mut title_row = if self.size.0 < 520. {
            col("Settings title").gap(Space::S2).child(title)
        } else {
            row("Settings title")
                .items_center()
                .gap(Space::S3)
                .child(title.fill())
        };
        if let Some(bot) = bot {
            title_row = title_row.child(self.pause_card(engine, bot.paused));
        }
        col("Bot settings header")
            .gap(Space::S2)
            .child(row("Settings navigation").child(back).child(spacer()))
            .child(title_row)
            .child(
                col("Settings navigation strip")
                    .child(self.tabs())
                    .child(divider(Line::Divider)),
            )
    }

    fn pause_card(&self, engine: &mut TextEngine, paused: bool) -> El {
        let mut bar = row("Bot pause row")
            .id(PAUSE_CARD)
            .items_center()
            .gap(Space::S2)
            .semantics(Role::Group)
            .name(Words::BotsPause);
        let status = if paused {
            Words::BotsPaused
        } else {
            Words::MetricsRunning
        };
        bar = bar
            .child(
                text("●")
                    .named("Bot status indicator")
                    .ink(if paused { Ink::Hint } else { Ink::Success })
                    .role(roles::HINT),
            )
            .child(
                text(self.words(status))
                    .named("Bot status")
                    .id(PAUSED_NOTICE)
                    .ink(Ink::Secondary)
                    .role(roles::ROW)
                    .truncate(),
            );
        if self.settings.is_pending(Change::Pause) || self.settings.is_pending(Change::Resume) {
            return bar.child(line(
                "Pause pending",
                PAUSE_PENDING,
                self.words(if paused {
                    Words::BotsResuming
                } else {
                    Words::BotsPausing
                }),
                Ink::Hint,
            ));
        }
        bar.child(self.button_led(
            engine,
            "Bot pause",
            PAUSE,
            self.words(if paused {
                Words::BotsResume
            } else {
                Words::BotsPause
            }),
            ActionStyle::Secondary,
            !self.settings.can_toggle_pause(),
            lead(if paused { icons::PLAY } else { icons::PAUSE }),
        ))
    }

    pub(in crate::bots::view) fn region(&self, engine: &mut TextEngine) -> El {
        if let Some(dialog) = &self.avatar_dialog {
            return self.avatar_page(engine, dialog);
        }
        self.settings_base(engine)
    }

    pub(in crate::bots::view) fn settings_base(&self, engine: &mut TextEngine) -> El {
        let mut content = col("Bot settings content")
            .pad_y(Space::S5)
            .gap(Space::S6)
            .child(self.page_header(engine));
        if let Some(words) = self.settings.notice_words() {
            content = content.child(line(
                "Bot settings notice",
                SETTINGS_NOTICE,
                self.create_notice_words(words),
                Ink::Accent,
            ));
        }
        if let Some(words) = self.settings.delivering_line() {
            content = content.child(line(
                "Bot settings delivering",
                SETTINGS_DELIVERING,
                self.words(words),
                Ink::Secondary,
            ));
        }
        if let Some(bot) = self.settings.bot() {
            content = match self.settings_page {
                Page::General => content
                    .child(self.about_card(engine))
                    .child(divider(Line::Divider))
                    .child(self.agent_card(engine))
                    .child(divider(Line::Divider))
                    .child(self.folder_card(engine, &bot.config.working_folder))
                    .child(self.disclosure_box()),
                Page::Library => content.child(self.library_card(engine)),
                Page::Access => content
                    .child(self.access_section(engine, self.settings.is_pending(Change::Access))),
            };
        }
        let scroll = scroll_y("Bot settings")
            .id(SETTINGS)
            .offset(
                self.avatar_dialog
                    .as_ref()
                    .map_or(self.scroll, |a| a.previous_scroll),
            )
            .scrollbar()
            .fill()
            .child(measure(content));
        let mut root = col("Bot settings page")
            .id(PAGE)
            .fill()
            .semantics(Role::Group)
            .name(Words::BotsSettingsTitle)
            .child(scroll);
        if self.settings.bot().is_some() {
            root = root.child(measure(self.page_footer(engine)));
        }
        root
    }

    fn page_footer(&self, engine: &mut TextEngine) -> El {
        let s = &self.settings;
        let l = &self.library;
        let (save, discard, can_save, can_discard, pending) = match self.settings_page {
            Page::General => (
                if s.identity_dirty() {
                    SAVE_NAME
                } else {
                    SAVE_MODEL
                },
                DISCARD,
                s.can_save_general(),
                s.general_dirty() && !s.general_pending(),
                if s.is_pending(Change::Name) {
                    Some(NAME_PENDING)
                } else if s.is_pending(Change::Model) {
                    Some(MODEL_PENDING)
                } else {
                    None
                },
            ),
            Page::Access => (
                SAVE_ACCESS,
                DISCARD,
                s.can_save_access(),
                s.access_edited() && !s.is_pending(Change::Access),
                s.is_pending(Change::Access).then_some(ACCESS_PENDING),
            ),
            Page::Library => (
                library::SAVE,
                library::DISCARD,
                s.bot().is_some_and(|b| l.can_save(b)) && !s.delivering(),
                l.dirty() && s.bot().is_some_and(|b| l.can_edit(b)) && !s.delivering(),
                None,
            ),
        };
        let mut actions = row("Settings actions").gap(Space::S2).items_center();
        if let Some(key) = pending {
            actions = actions.child(line(
                "Saving settings",
                key,
                self.words(Words::BotsSaving),
                Ink::Secondary,
            ));
        } else {
            if self.dirty(self.settings_page) {
                actions = actions.child(self.button(
                    engine,
                    "Discard changes",
                    discard,
                    self.words(Words::BotsDiscardChanges),
                    ActionStyle::Ghost,
                    !can_discard,
                ));
            }
            let label = if self.settings_page == Page::Library && l.retrying() {
                Words::BotsRetry
            } else {
                Words::BotsSaveChanges
            };
            actions = actions.child(self.button(
                engine,
                "Save changes",
                save,
                self.words(label),
                ActionStyle::Primary,
                !can_save,
            ));
        }
        let mut footer = row("Settings footer")
            .items_center()
            .gap(Space::S2)
            .pad_y(Space::S3);
        if self.dirty(self.settings_page) && pending.is_none() && self.size.0 > 440. {
            footer = footer.child(
                text(self.words(Words::BotsDirty))
                    .named("Unsaved changes")
                    .role(roles::ROW)
                    .ink(Ink::Secondary)
                    .fill()
                    .truncate(),
            );
        } else if self.settings_page == Page::General && s.model_saved() && !s.general_dirty() {
            footer = footer.child(
                line(
                    "Bot model saved",
                    MODEL_SAVED,
                    self.words(Words::BotsSaved),
                    Ink::Secondary,
                )
                .fill(),
            );
        } else {
            footer = footer.child(spacer());
        }
        col("Settings footer area")
            .child(divider(Line::Divider))
            .child(footer.child(actions))
    }

    fn about_card(&self, engine: &mut TextEngine) -> El {
        let pending = self.settings.general_pending();
        let name = self.settings.name_shown();
        let picked = self.settings.avatar_shown();
        let preview = || {
            leaf(
                "Current Bot avatar",
                faces::FaceLeaf::still(picked, name, PREVIEW),
            )
            .decorative()
        };
        let field = leaf(
            "Bot name field",
            FieldLeaf {
                input: self.name_input_with(engine),
                placeholder: self.words(Words::BotsName),
                focused: self.focus == Some(NAME_FIELD),
            },
        )
        .semantic()
        .fill()
        .max_w(NAME_WIDTH)
        .id(NAME_FIELD)
        .hit()
        .focusable()
        .name(Words::BotsSettingsName);
        let field = col("Bot name")
            .gap(Space::S2)
            .child(control_label(self.words(Words::BotsSettingsName)))
            .child(
                row("Bot name row")
                    .child(field)
                    .child(spacer().fill_weight(MARGIN_WEIGHT)),
            );
        let mut faces = row("Quick avatar choices")
            .id(IDENTITY_FACES)
            .gap(Space::S1)
            .items_center()
            .semantics(Role::Group)
            .name(Words::BotsNewBotAvatar);
        let first = picked / 6 * 6;
        for face in first..first + 6 {
            faces = faces.child(
                leaf(
                    "Bot avatar",
                    new_bot::TileLeaf {
                        face,
                        name: name.into(),
                        pose: koru_draw::face::FacePose::STILL,
                        side: faces::RAIL_FACE,
                    },
                )
                .semantic()
                .id(identity_face_key(face))
                .hit()
                .focusable()
                .semantics(Role::Button)
                .name_text(fill(
                    t(self.lang, Words::BotsNewBotFace),
                    &[&(face + 1).to_string()],
                ))
                .selected(face == picked)
                .disabled(pending),
            );
        }
        let change = self.button_led(
            engine,
            "Change avatar",
            CHANGE_AVATAR,
            self.words(Words::BotsChangeAvatar),
            ActionStyle::Secondary,
            pending,
            lead(icons::IMAGE),
        );
        let wide = self.size.0 >= 600.;
        let details = if wide {
            field.child(
                row("Bot avatar choices")
                    .gap(Space::S4)
                    .items_center()
                    .child(faces)
                    .child(change),
            )
        } else {
            let name = row("Bot identity")
                .gap(Space::S3)
                .items_center()
                .child(preview())
                .child(field.fill());
            let mut details = col("Identity controls").gap(Space::S3).child(name);
            if self.size.0 >= 288. {
                details = details.child(faces);
            }
            details.child(row("Avatar action").child(change))
        };
        let about = section(ABOUT_CARD, Words::BotsSettingsTitle);
        if wide {
            about.child(
                row("Identity")
                    .items_center()
                    .gap(Space::S5)
                    .child(preview())
                    .child(details.fill()),
            )
        } else {
            about.child(details)
        }
    }

    pub(super) fn defaults_section(&self, engine: &mut TextEngine) -> El {
        let pending = self.settings.general_pending() || self.cloud_placed;
        let compact = self.size.0 < 560.;
        let mut title = if compact {
            col("Defaults title")
                .gap(Space::S1)
                .child(heading(self.words(Words::BotsDefaults)))
        } else {
            row("Defaults title")
                .items_center()
                .child(heading(self.words(Words::BotsDefaults)).fill())
        };
        if koru_features::agents() {
            title = title.child(self.button_led(
                engine,
                "Manage agent providers",
                MANAGE,
                self.words(Words::AiPickerManageAgents),
                ActionStyle::Ghost,
                false,
                lead(icons::POP_OUT),
            ));
        }
        let mut model_label = self.model_chip_words();
        if let Some(account) = self
            .agent_provider()
            .and_then(|provider| self.conversation.as_ref()?.active_account_label(&provider))
        {
            model_label.push_str("  ·  ");
            model_label.push_str(&account);
        }
        let model = col("Model selection")
            .gap(Space::S2)
            .child(control_label(self.words(Words::BotsAgent)))
            .child(
                row("Model field").child(
                    leaf(
                        "Bot model chip",
                        DropdownLeaf {
                            label: model_label.clone(),
                            width: koru_ui::Dropdown::MIN_W,
                            open: self.agent.as_deref().is_some_and(|a| a.picker_open),
                            focused: self.focus == Some(MODEL_CHIP),
                        },
                    )
                    .semantic()
                    .id(MODEL_CHIP)
                    .hit()
                    .focusable()
                    .disabled(pending)
                    .semantics(Role::Button)
                    .name_text(model_label)
                    .fill(),
                ),
            );
        let mut fields = if compact {
            col("Conversation defaults").gap(Space::S3).child(model)
        } else {
            row("Conversation defaults")
                .gap(Space::S4)
                .child(model.fill_weight(1.4))
        };
        let account_tools = self.cloud_placed
            && (self.cloud_treg
                || self
                    .settings
                    .bot()
                    .is_some_and(|bot| bot.config.model.provider.as_str() == "agent-grok"));
        if account_tools
            && (self.cloud_permission.pending() || self.cloud_permission.full.is_none())
        {
            let mode = col("Permission")
                .gap(Space::S2)
                .child(control_label(self.words(Words::AiAgentAsks)))
                .child(
                    row("Permission field").child(
                        self.button(
                            engine,
                            "Cloud account tool permission",
                            MODE_CHIP,
                            self.words(if self.cloud_permission.failed {
                                Words::TryAgain
                            } else {
                                Words::BotsSaving
                            }),
                            ActionStyle::Secondary,
                            !self.cloud_permission.failed,
                        )
                        .fill(),
                    ),
                );
            fields = fields.child(if compact { mode } else { mode.fill() });
        } else if (!self.cloud_placed || account_tools)
            && let Some(mode) = self.mode_chip_row()
        {
            let inks = modes::elements::mode_inks(mode.tone, mode.full_access);
            let mode = col("Permission")
                .gap(Space::S2)
                .child(control_label(self.words(Words::AiAgentAsks)))
                .child(
                    row("Permission field").child(
                        self.button_led(
                            engine,
                            "Bot mode chip",
                            MODE_CHIP,
                            mode.title,
                            ActionStyle::Secondary,
                            self.settings.general_pending(),
                            Some(Lead {
                                glyph: mode.icon,
                                ink: inks.icon,
                                label: Some(inks.title),
                            }),
                        )
                        .fill(),
                    ),
                );
            fields = fields.child(if compact { mode } else { mode.fill() });
        }
        let mut content = section(AGENT_CARD, Words::BotsDefaults)
            .child(title)
            .child(fields)
            .child(line(
                "Bot model note",
                MODEL_NOTE,
                self.words(if account_tools {
                    self.cloud_permission_note()
                } else if self.cloud_placed {
                    Words::BotsRunsCloud
                } else {
                    Words::BotsAppliesToNewConversations
                }),
                Ink::Secondary,
            ));
        if let Some(words) = self.agent_readiness_words() {
            content = content.child(line(
                "Bot agent readiness",
                AGENT_READINESS,
                words,
                Ink::Accent,
            ));
        }
        content
    }

    fn folder_card(&self, engine: &mut TextEngine, folder: &str) -> El {
        let settings = &self.settings;
        let mut local = col("Run location")
            .gap(Space::S1)
            .child(heading(self.words(Words::BotsNewBotRunsWhere)))
            .child(line(
                "Bot runs here",
                RUNS_HERE,
                self.words(if self.cloud_placed {
                    Words::BotsRunsCloud
                } else {
                    Words::BotsNewBotLocalNote
                }),
                Ink::Secondary,
            ));
        if !self.cloud_placed && !new_bot::CLOUD_AVAILABLE {
            local = local.child(new_bot::cloud_note(self.lang));
        }
        let track = new_bot::device_track(self.lang, false, self.cloud_placed, !self.cloud_placed);
        let location = if self.size.0 < 660. {
            local.child(track)
        } else {
            row("Execution")
                .items_center()
                .gap(Space::S4)
                .child(local.fill())
                .child(track.w(DEVICE_WIDTH))
        };
        if self.cloud_placed {
            return section(FOLDER_CARD, Words::BotsNewBotRunsWhere).child(location);
        }
        let path = row("Working folder path")
            .gap(Space::S2)
            .items_center()
            .pad_x(Space::S3)
            .pad_y(Space::S1)
            .bg(Surface::Ground)
            .radius(Radius::M)
            .child(
                icon(icons::FOLDER, IconSize::S)
                    .decorative()
                    .ink(Ink::Secondary),
            )
            .child(
                text(folder.to_owned())
                    .named("Bot folder path")
                    .id(FOLDER_PATH)
                    .role(roles::ROW)
                    .fill()
                    .truncate_middle(),
            )
            .child(icon_action(
                "Copy folder path",
                COPY,
                icons::COPY,
                self.words(Words::BotsCopyPath),
                false,
            ));
        let action = if settings.is_pending(Change::Folder) {
            line(
                "Bot folder pending",
                FOLDER_PENDING,
                self.folder_pending_words(),
                Ink::Hint,
            )
        } else {
            self.button(
                engine,
                "Bot change folder",
                CHANGE_FOLDER,
                self.words(Words::BotsChangeFolder),
                ActionStyle::Secondary,
                !settings.can_choose_folder(),
            )
        };
        let mut card = section(FOLDER_CARD, Words::BotsFolder)
            .child(location)
            .child(control_label(self.words(Words::BotsFolder)))
            .child(
                row("Bot folder actions")
                    .gap(Space::S2)
                    .items_center()
                    .child(path.fill())
                    .child(action),
            );
        if !settings.folder_changeable() {
            card = card.child(line(
                "Bot folder move hint",
                FOLDER_MOVE_HINT,
                self.words(Words::BotsFolderMoveHint),
                Ink::Secondary,
            ));
        }
        if let Some(note) = self.folder_move_words() {
            card = card.child(line(
                "Bot folder move note",
                FOLDER_MOVE_NOTE,
                note,
                Ink::Secondary,
            ));
        }
        card
    }

    fn disclosure_box(&self) -> El {
        row("Bot disclosures")
            .gap(Space::S2)
            .pad(Space::S4)
            .bg(Surface::Ground)
            .radius(Radius::M)
            .child(
                icon(icons::KEY, IconSize::S)
                    .decorative()
                    .ink(Ink::Secondary),
            )
            .child(self.disclosures().fill())
    }

    pub(in crate::bots::view) fn scope_key(&self) -> Option<Key> {
        let (profile, revision) = self.scope_ready?;
        let bot = self.settings.bot()?;
        if bot.revision != revision || !bot.lifecycle.is_active() {
            return None;
        }
        Some(Key::model(
            profile.as_u128() ^ bot.id.as_uuid().as_u128() ^ u128::from(revision),
            "bot-scope",
        ))
    }

    fn scope_section(&self, card: El, pending: bool) -> El {
        let Some(key) = self.scope_key() else {
            return card;
        };
        let on = self.settings.global();
        let disabled = pending || self.settings.delivering();
        let mut card = card.child(
            row("Global Bot scope")
                .items_center()
                .gap(Space::S2)
                .child(
                    text(self.words(Words::BotAcrossProfile))
                        .named("Scope heading")
                        .role(roles::POPOVER_HEADING)
                        .weight(FontWeight::SemiBold)
                        .fill()
                        .wrap(),
                )
                .child(
                    leaf(
                        "Profile availability",
                        ToggleLeaf {
                            on,
                            enabled: !disabled,
                            pending,
                            focused: self.focus == Some(key),
                            rtl: self.lang.is_rtl(),
                        },
                    )
                    .semantic()
                    .id(key)
                    .hit()
                    .focusable()
                    .disabled(disabled)
                    .semantics(Role::Button)
                    .selected(on)
                    .name(Words::BotAcrossProfile),
                ),
        );
        for (label, k, w) in [
            (
                "Scope and page access",
                SCOPE_ACCESS,
                Words::BotGlobalAccess,
            ),
            ("Additional Bot tools", SCOPE_TOOLS, Words::BotGlobalTools),
            ("Local file access", SCOPE_FILES, Words::BotGlobalFiles),
        ] {
            card = card.child(line(label, k, self.words(w), Ink::Secondary));
        }
        card.child(divider(Line::Divider))
    }

    pub(super) fn access_section(&self, engine: &mut TextEngine, pending: bool) -> El {
        let pending = pending || self.settings.is_pending(Change::Scope);
        let selected = usize::from(self.access_shown() == BotAccess::Workspace);
        let hovered = (self.hot == Some(ACCESS_CHOICE))
            .then_some(self.hot_segment)
            .flatten();
        let choice = leaf(
            "Bot access choice",
            ChoiceLeaf::new(engine, self.choice_labels(), selected, hovered, pending),
        )
        .semantic()
        .id(ACCESS_CHOICE)
        .hit()
        .focusable()
        .disabled(pending)
        .name(Words::BotsAccess);
        let mut content = self
            .scope_section(section(ACCESS_CARD, Words::BotsAccess), pending)
            .child(heading(self.words(Words::BotsAccessHeading)))
            .child(line(
                "Bot access summary",
                ACCESS_SUMMARY,
                self.access_summary(),
                Ink::Secondary,
            ))
            .child(row("Bot access row").child(choice.fill()))
            .child(
                row("Selected pages")
                    .gap(Space::S2)
                    .items_center()
                    .child(
                        control_label(self.words(Words::BotsSelectedPages))
                            .id(SELECTED_PAGES_TITLE)
                            .fill(),
                    )
                    .child(self.button_led(
                        engine,
                        "Bot add page",
                        ADD_PAGE,
                        self.words(Words::BotsAddPage),
                        ActionStyle::Secondary,
                        pending,
                        lead(icons::PLUS),
                    )),
            );
        let mut list = col("Access list")
            .bg(Surface::Ground)
            .radius(Radius::M)
            .pad(Space::S3)
            .gap(Space::S2);
        if self.pages_shown().is_empty() {
            list = list.child(
                row("Empty selection")
                    .items_center()
                    .gap(Space::S3)
                    .child(
                        icon(icons::FILES, IconSize::S)
                            .decorative()
                            .ink(Ink::Secondary),
                    )
                    .child(
                        text(self.words(Words::BotsAccessEmpty))
                            .named("Access empty state")
                            .role(roles::ROW)
                            .fill()
                            .wrap(),
                    ),
            );
        }
        for page in self.pages_shown() {
            let title = self.page_title(page);
            list = list.child(
                row("Bot selected page")
                    .id(page_key(page))
                    .gap(Space::S2)
                    .items_center()
                    .child(
                        icon(icons::FILE, IconSize::S)
                            .decorative()
                            .ink(Ink::Secondary),
                    )
                    .child(
                        text(title.clone())
                            .named("Bot selected page title")
                            .role(roles::ROW)
                            .fill()
                            .truncate(),
                    )
                    .child(icon_action(
                        "Bot remove page",
                        remove_key(page),
                        icons::WINDOW_CLOSE,
                        fill(t(self.lang, Words::BotsRemovePage), &[&title]),
                        pending,
                    )),
            );
        }
        content = content.child(list).child(divider(Line::Divider));
        self.may_ask_rows(content, pending)
            .child(divider(Line::Divider))
            .child(heading(self.words(Words::BotsRulesScope)))
            .child(self.disclosure_box())
    }
}

pub(in crate::bots::view) fn icon_action(
    name: &'static str,
    key: Key,
    glyph: char,
    label: String,
    disabled: bool,
) -> El {
    leaf(name, IconLeaf { glyph, disabled })
        .semantic()
        .id(key)
        .hit()
        .focusable()
        .disabled(disabled)
        .states(&super::super::actions::ICON_STATES)
        .semantics(Role::Button)
        .name_text(label)
}

use koru_draw::el::{Look, Ring, StateRecipe};
static AVATAR_STATES: StateRecipe = StateRecipe {
    name: "Avatar choice",
    base: Look::NONE,
    selected: Look::bg(Surface::Selected),
    hover: Look::bg(Surface::Hover),
    pressed: Look::bg(Surface::Selected),
    selected_hover: Look::NONE,
    selected_pressed: Look::NONE,
    disabled: Look::NONE,
    focus: Some(Ring::Line(Line::Focus)),
};
