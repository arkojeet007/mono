// SPDX-License-Identifier: MPL-2.0
//! Profile is a summary. Each edit goes to the existing page or settings draft.
use super::*;
use koru_ai_core::bots::BotAccess;
use koru_draw::{
    el::{Action as Event, icon},
    icons,
    theme::{IconSize, Radius},
};

pub(crate) const EDIT: Key = Key::surface(SURFACE, "profile-edit");
pub(crate) const MODEL: Key = Key::surface(SURFACE, "profile-model");
pub(crate) const KNOWLEDGE: Key = Key::surface(SURFACE, "profile-knowledge");
pub(crate) const MEMORY: Key = Key::surface(SURFACE, "profile-memory");
pub(crate) const ACCESS: Key = Key::surface(SURFACE, "profile-access");
pub(crate) const PLACE: Key = Key::surface(SURFACE, "profile-location");
pub(super) const FIELDS: [Key; 5] = [EDIT, MODEL, KNOWLEDGE, MEMORY, ACCESS];

#[cfg(all(windows, feature = "cloud-bot-preview"))]
impl BotView {
    pub(crate) fn show_profile(&mut self, visible: bool) {
        if visible {
            self.profile_read.get_or_insert_with(Default::default);
        } else {
            self.profile_read = None;
        }
    }

    pub(in crate::bots::view) fn profile_pass(&mut self) -> bool {
        let (Some(bot), Some(read), Some(saved), Some(link)) = (
            self.context_bot(),
            self.profile_read.as_mut(),
            self.settings.bot(),
            self.link.as_ref(),
        ) else {
            return false;
        };
        read.pass(link, bot, saved.revision)
    }

    pub(crate) fn context_profile(&self, tab: u64) -> Option<Data> {
        use crate::bots::link::profile::Details;
        use koru_ai_ui::agent_catalog::config::picker::{DEFAULT_MODEL, inputs};
        let mut data = self.context_subject(tab)?;
        let saved = self.settings.bot().filter(|b| b.id == data.bot);
        let fallback;
        let details = match self
            .profile_read
            .as_ref()
            .and_then(|read| read.get(data.bot))
        {
            Some(d) => Some(d),
            None => {
                fallback = saved.map(Details::from_bot);
                fallback.as_ref()
            }
        };
        data.section = Section::BotProfile;
        data.profile = Some(Profile {
            workspace: saved.and_then(|_| self.home_name()),
            home: details.map(|d| d.home),
            model: match details.map(|d| d.model.as_str()) {
                Some(DEFAULT_MODEL | "") => self.words(Words::AiModelAgentDefault),
                Some(model) => inputs::fallback_label(model, ""),
                None => String::new(),
            },
            instructions: details.and_then(|d| d.instructions.clone()),
            knowledge: details.and_then(|d| d.knowledge),
            memory: details.and_then(|d| d.memory.clone()),
            access: details.and_then(|d| d.access),
            location: ("", ""),
            move_label: "",
            placed: false,
            enabled: false,
        });
        Some(data)
    }
}

fn heading(label: &str) -> El {
    text(label).role(roles::META).ink(Ink::Secondary).truncate()
}

fn button(el: El, key: Key, name: &str) -> El {
    el.id(key)
        .radius(Radius::M)
        .states(&ROW_STATES)
        .hit()
        .focusable()
        .action(Event::Click)
        .action(Event::Focus)
        .semantics(Role::Button)
        .name_text(name)
}

fn field(lang: Lang, glyph: char, label: &str, value: &str, action: Option<Key>) -> El {
    let mut parts = vec![
        icon(glyph, IconSize::M).decorative().ink(Ink::Secondary),
        text(label).role(roles::ROW).truncate(),
        col("Profile value")
            .fill()
            .items_end()
            .child(heading(value)),
    ];
    if action.is_some() {
        parts.push(
            icon(
                if lang.is_rtl() {
                    icons::CARET_LEFT
                } else {
                    icons::CARET_RIGHT
                },
                IconSize::S,
            )
            .decorative()
            .ink(Ink::Secondary),
        );
    }
    if lang.is_rtl() {
        parts.reverse();
    }
    let line = row("Profile field")
        .items_center()
        .gap(Space::S2)
        .pad_y(Space::S2)
        .children(parts);
    if let Some(key) = action {
        let name = if value.is_empty() {
            label.to_owned()
        } else {
            format!("{label} · {value}")
        };
        button(line, key, &name)
    } else {
        line
    }
}

pub(super) fn content(data: &Data, profile: &Profile) -> El {
    let lang = data.lang;
    let label = |key| t(lang, key);
    let mut card = col("Instructions")
        .bg(koru_draw::theme::Surface::Hover)
        .radius(Radius::M)
        .gap(Space::S2)
        .pad(Space::S3)
        .child(heading(label(Words::BotsRoutineInstructions)));
    if let Some(body) = &profile.instructions {
        card = card.child(text(body).role(roles::ROW).wrap());
    }
    let edit = label(Words::BotProfileEdit);
    card = card.child(button(
        row("Edit instructions")
            .items_center()
            .gap(Space::S1_5)
            .pad_y(Space::S1)
            .child(
                icon(icons::PENCIL, IconSize::S)
                    .decorative()
                    .ink(Ink::Secondary),
            )
            .child(heading(edit)),
        EDIT,
        edit,
    ));

    let pages = profile
        .knowledge
        .map(|count| {
            koru_i18n::fill(
                label(if count == 1 {
                    Words::BotProfilePage
                } else {
                    Words::BotProfilePages
                }),
                &[&count.to_string()],
            )
        })
        .unwrap_or_default();
    let memory = if profile.memory.is_some() {
        label(Words::BotProfileOpen)
    } else if profile.knowledge.is_some() {
        label(Words::BotsMemoryCreate)
    } else {
        ""
    };
    let access = match profile.access {
        Some(BotAccess::Default) => label(Words::BotsSelectedPages),
        Some(BotAccess::Workspace) => label(Words::CloudInventoryWorkspace),
        None => "",
    };
    let mut setup = col("Profile setup")
        .gap(Space::S0_5)
        .child(heading(label(Words::BotProfileSetup)).pad_bottom(Space::S1));
    if let Some(home) = profile.workspace.as_deref().filter(|s| !s.is_empty()) {
        setup = setup.child(field(
            lang,
            icons::PANEL_LEFT,
            label(Words::CloudInventoryWorkspace),
            home,
            None,
        ));
    }
    setup = setup
        .child(field(
            lang,
            icons::SPARKLE,
            label(Words::DelegateModelLabel),
            &profile.model,
            Some(MODEL),
        ))
        .child(field(
            lang,
            icons::FILES,
            label(Words::BotsKnowledge),
            &pages,
            Some(KNOWLEDGE),
        ))
        .child(field(
            lang,
            icons::NOTE,
            label(Words::BotsMemory),
            memory,
            Some(MEMORY),
        ))
        .child(field(
            lang,
            icons::KEY,
            label(Words::BotsAccess),
            access,
            Some(ACCESS),
        ));

    let mut content = col("Bot profile")
        .pad_y(Space::S4)
        .gap(Space::S5)
        .child(card)
        .child(setup);
    if !profile.move_label.is_empty() {
        let (place, status) = profile.location;
        let (name, mode) = if profile.placed {
            (data.pod_name.as_deref().unwrap_or(place), status)
        } else {
            (status, "")
        };
        let (here, there) = if profile.placed {
            (icons::CLOUD, icons::DESKTOP)
        } else {
            (icons::DESKTOP, icons::CLOUD)
        };
        let group = col("Profile location")
            .gap(Space::S0_5)
            .child(heading(label(Words::BotProfileLocation)).pad_bottom(Space::S1))
            .child(field(lang, here, name, mode, None).id(PLACE))
            .child(
                field(lang, there, profile.move_label, "", Some(MOVE)).disabled(!profile.enabled),
            );
        content = content.child(group);
    }
    content
}
