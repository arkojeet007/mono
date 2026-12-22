// SPDX-License-Identifier: MPL-2.0

//! Room transcript facts stay keyed by the actual sender and message.
//! The roster can name an invitation, but never grants membership.
use super::*;
use koru_ai_core::bots::BotId;
use koru_draw::el::Key as Control;

#[derive(Default)]
struct WorkspaceNames {
    profile: Option<Uuid>,
    names: HashMap<Uuid, String>,
    revision: u64,
}

thread_local! {
    // Launcher supplies the same active profile to every pane. Replace the
    // map on a profile change so no previous account's titles survive.
    static WORKSPACES:std::cell::RefCell<WorkspaceNames>=Default::default();
}

pub(super) fn origin_revision() -> u64 {
    WORKSPACES.with(|map| map.borrow().revision)
}

impl ChatSurface {
    pub(crate) fn install_bot_workspace_names<'a>(
        profile: Uuid,
        names: impl Iterator<Item = (Uuid, &'a str)> + Clone,
    ) -> u64 {
        WORKSPACES.with(|map| {
            let mut old = map.borrow_mut();
            if old.profile != Some(profile)
                || old.names.len() != names.clone().count()
                || names
                    .clone()
                    .any(|(id, name)| old.names.get(&id).map(String::as_str) != Some(name))
            {
                old.profile = Some(profile);
                old.names = names.map(|(id, name)| (id, name.to_string())).collect();
                old.revision = old.revision.wrapping_add(1);
            }
            old.revision
        })
    }

    pub(crate) fn workspace_labels_changed(&self) -> bool {
        self.managed
            .as_ref()
            .is_some_and(|state| state.navigation.origin_revision != origin_revision())
    }
}

pub(super) fn origin_label(
    snapshot: &wire::Snapshot,
    m: &wire::Message,
    lang: koru_i18n::Lang,
) -> Option<String> {
    let space = m.workspace?;
    let by = if m.sender.starts_with("person:") {
        t(lang, Words::SetupYouLabel).to_string()
    } else {
        speaker(snapshot, m, lang)?.0
    };
    let name = WORKSPACES
        .with(|map| {
            let names = map.borrow();
            if names.profile? != snapshot.conversation.chat.profile_id?.as_uuid() {
                return None;
            }
            names
                .names
                .get(&space.as_uuid())
                .filter(|s| !s.trim().is_empty())
                .cloned()
        })
        .unwrap_or_else(|| t(lang, Words::BotOriginUnavailable).to_owned());
    Some(format!("{by} · {name}"))
}

pub(super) fn is_lead(snapshot: &wire::Snapshot, sender: Uuid) -> bool {
    snapshot.room.as_ref().and_then(|room| room.lead_bot) == Some(sender)
}

pub(super) fn speaker(
    snapshot: &wire::Snapshot,
    message: &wire::Message,
    lang: koru_i18n::Lang,
) -> Option<(String, Option<u8>)> {
    let sender = message.sender.parse::<Uuid>().ok()?;
    let recorded = snapshot
        .room
        .as_ref()
        .and_then(|room| room.participants.iter().find(|p| p.bot_id == sender))
        .or_else(|| message.sender_info.as_ref().filter(|p| p.bot_id == sender));
    if let Some(p) = recorded {
        let name = if p.deleted {
            t(lang, Words::RoomChatRemoved).replace("{name}", &p.name)
        } else {
            p.name.clone()
        };
        return Some((name, p.avatar));
    }
    let p = snapshot.participants.iter().find(|p| p.bot == sender)?;
    Some((
        crate::bot_presentation::participant_name(p, lang).to_owned(),
        None,
    ))
}

pub(super) fn suggestion<'a>(
    snapshot: &wire::Snapshot,
    message: &wire::Message,
    roster: &'a HashMap<Uuid, String>,
    lang: koru_i18n::Lang,
) -> Option<(BotId, String, &'a str)> {
    // Never interpret a suggestion in generated Markdown or arbitrary
    // references on an ordinary message as an invitation.
    if message.kind != "setup_note" || !snapshot.joined {
        return None;
    }
    let [reference] = message.content.references.as_slice() else {
        return None;
    };
    if reference["kind"] != "suggest_participant" {
        return None;
    }
    let id = reference["bot"].as_str()?.parse::<Uuid>().ok()?;
    let sender = message.sender.parse::<Uuid>().ok()?;
    if id == sender || id.is_nil() {
        return None;
    }
    if let Some(room) = &snapshot.room {
        if !room
            .participants
            .iter()
            .any(|p| p.bot_id == sender && p.active)
            || room.participants.iter().any(|p| p.bot_id == id)
            || room.participants.iter().filter(|p| !p.deleted).count() >= 8
        {
            return None;
        }
    } else if !snapshot
        .participants
        .iter()
        .any(|p| p.bot == sender && !p.deleted)
        || snapshot.participants.iter().any(|p| p.bot == id)
    {
        return None;
    }
    let name = roster.get(&id)?.trim();
    if name.is_empty() {
        return None;
    }
    Some((
        BotId::from_uuid(id),
        speaker(snapshot, message, lang)?.0,
        name,
    ))
}

impl State {
    fn room_key(&self, row: &Row) -> Control {
        Control::model(self.room_token.as_u128() ^ row.id.as_u128(), "room-action")
    }
}

impl ChatSurface {
    /// Main and the side pane already project the same native group for
    /// in-chat decisions. Publish only visible rows in the active transcript.
    pub(crate) fn room_controls(&self) -> Option<BotWorkSemantics> {
        let state = self.managed.as_ref()?;
        let nav = &state.navigation;
        if nav.room_actions.is_empty() && nav.room_speakers.is_empty()
            || self.observing_bot_thread()
        {
            return None;
        }
        let area = self.conversation_hit_rect;
        if area.h <= 0. || area.w <= 0. {
            return None;
        }
        // The speaker rows share message order. Seek to the viewport rather
        // than scanning the history on each accessibility revision check.
        let start = nav.room_speakers.partition_point(|&(index, _)| {
            let row = &nav.rows[index];
            row.top + row.height <= self.conversation_scroll
        });
        let mut details = String::new();
        for &(index, sequence) in &nav.room_speakers[start..] {
            let row = &nav.rows[index];
            if row.top >= self.conversation_scroll + area.h {
                break;
            }
            if row.top.is_finite()
                && let Some(message) = state.messages.get(&sequence)
            {
                if !details.is_empty() {
                    details.push('\n');
                }
                details.push_str(&row.heading);
                if message.kind == "setup_note" {
                    details.push_str(" · ");
                    details.push_str(&row.body);
                } else {
                    if row
                        .targets
                        .first()
                        .is_some_and(|speaker| is_lead(&state.snapshot, speaker.bot.as_uuid()))
                    {
                        details.push_str(" · ");
                        details.push_str(t(self.lang, Words::RoomPaneLead));
                    }
                    details.push('\n');
                    details.extend(message.content.body.chars().take(512));
                }
            }
        }
        let mut focus = Control::model(nav.room_token.as_u128(), "room-composer");
        let mut controls = vec![];
        for &i in &nav.room_actions {
            if nav.pending.is_some() {
                break;
            }
            let row = &nav.rows[i];
            let bounds = row.rect(area, self.conversation_scroll);
            if !bounds.y.is_finite() || !bounds.intersects(area) {
                continue;
            }
            let key = nav.room_key(row);
            if self.focus == Focus::ManagedNavigation && nav.cursor == i {
                focus = key;
            }
            controls.push(BotWorkControl {
                key,
                bounds,
                name: format!("{} · {}", row.heading, row.label),
            });
        }
        if controls.is_empty() && details.is_empty() {
            return None;
        }
        Some(BotWorkSemantics {
            bounds: area,
            focus,
            controls,
            details,
            name: state.snapshot.conversation.chat.title.clone(),
        })
    }

    pub(crate) fn room_focus(&mut self, key: Control, activate: bool) -> bool {
        if !self
            .room_controls()
            .is_some_and(|s| s.controls.iter().any(|c| c.key == key))
        {
            return false;
        }
        let nav = self.navigation_mut();
        let Some(index) = nav
            .room_actions
            .iter()
            .copied()
            .find(|&i| nav.room_key(&nav.rows[i]) == key)
        else {
            return false;
        };
        nav.cursor = index;
        nav.target_cursor = 0;
        self.focus = Focus::ManagedNavigation;
        self.composer.set_focused(false);
        !activate || self.activate_managed_navigation(index)
    }
}
