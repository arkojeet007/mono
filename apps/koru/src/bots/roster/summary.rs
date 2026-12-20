// SPDX-License-Identifier: MPL-2.0
//! Flat-row display and unread facts, independent of conversation activity.
use super::*;

pub(super) fn needs_attention(
    bot: &RosterBot,
    main_unread: bool,
    cloud_queue: Option<bool>,
) -> bool {
    main_unread
        || cloud_queue
            .unwrap_or_else(|| bot.summary.as_ref().is_some_and(|s| s.pending_results > 0))
        || bot
            .summary
            .as_ref()
            .is_some_and(|s| s.open_requests > 0 || s.failed_starts > 0)
}

pub(super) fn caption(bot: &RosterBot, lang: koru_i18n::Lang) -> String {
    let Some(summary) = &bot.summary else {
        return String::new();
    };
    if summary.open_requests > 0 {
        return ChatStatus::NeedsYou.spoken(lang).unwrap_or_default().into();
    }
    if summary.failed_starts > 0 {
        return koru_i18n::t(lang, koru_i18n::Key::BotsExchangeCouldNotStart).into();
    }
    summary
        .latest
        .as_ref()
        .map(|m| m.text.split_whitespace().collect::<Vec<_>>().join(" "))
        .unwrap_or_default()
}

/// A semibold Bot name above its last message (or amber allowance-paused status),
/// both at the UI's 14 px.
pub(super) fn labels(
    bot: &RosterBot,
    selected: bool,
    lang: koru_i18n::Lang,
    movement: Option<koru_ai_ui::bot_move::Badge>,
    allowance_subline: Option<String>,
) -> El {
    let mut labels = col("Bot labels").fill().gap(Space::S1).child(
        text(&bot.name)
            .named("Bot name")
            .role(roles::UI)
            .ink(if selected {
                Ink::Primary
            } else {
                Ink::Secondary
            })
            .weight(koru_draw::theme::FontWeight::SemiBold)
            .truncate(),
    );
    if let Some(subline) = allowance_subline {
        labels = labels.child(
            text(subline)
                .named("Bot allowance paused")
                .role(roles::META)
                .ink(Ink::Notice)
                .truncate(),
        );
        return labels;
    }
    use koru_ai_ui::bot_move::Badge;
    let preview = match movement {
        Some(Badge::Cloud) => "Moving to cloud…".into(),
        Some(Badge::UpgradeToDesktop) => "Upgrading to desktop…".into(),
        Some(Badge::DowngradeToLight) => "Downgrading to light…".into(),
        Some(Badge::Local) => "Moving to this device…".into(),
        Some(Badge::SignIn) => "Sign-in needed".into(),
        Some(Badge::Checking) => "Checking connection…".into(),
        Some(Badge::Reconnecting) => "Reconnecting to cloud…".into(),
        Some(Badge::Disconnected) => "Cloud connection lost".into(),
        Some(Badge::Ready | Badge::Desktop) => {
            let recent = caption(bot, lang);
            if recent.is_empty() {
                "Running in the cloud".into()
            } else {
                recent
            }
        }
        None => caption(bot, lang),
    };
    if !preview.is_empty() {
        labels = labels.child(
            text(preview)
                .named("Bot last message")
                .role(roles::UI)
                .ink(
                    if movement.is_some_and(|m| {
                        !matches!(m, Badge::Ready | Badge::Desktop | Badge::Disconnected)
                    }) {
                        Ink::Accent
                    } else {
                        Ink::Hint
                    },
                )
                .truncate(),
        );
    }
    labels
}

impl BotsRoster {
    pub(crate) fn main_message_metadata(
        &self,
    ) -> impl Iterator<Item = (BotId, koru_ai_core::ChatId, i64)> + '_ {
        self.bots.iter().map(|bot| {
            let at = bot
                .summary
                .as_ref()
                .and_then(|s| s.latest.as_ref())
                .map_or(0, |m| m.at_ms);
            (bot.id, bot.main_chat, at)
        })
    }
}

#[cfg(test)]
mod tests;
