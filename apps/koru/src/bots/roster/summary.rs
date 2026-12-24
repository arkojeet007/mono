// SPDX-License-Identifier: MPL-2.0
//! Flat-row display and unread facts, independent of conversation activity.
use super::*;

pub(super) fn needs_attention(
    bot: &RosterBot,
    main_unread: bool,
    pending_results: Option<bool>,
) -> bool {
    main_unread
        || pending_results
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

pub(super) fn placement_caption(
    bot: &RosterBot,
    lang: koru_i18n::Lang,
    movement: Option<koru_ai_ui::bot_move::Badge>,
    cloud: Option<&super::BotCloudStatus>,
    working: bool,
) -> String {
    use koru_ai_ui::bot_move::Badge;
    let quiet_pod_status = |cloud: &super::BotCloudStatus| -> String {
        if let Some(pos) = cloud.queued.filter(|p| *p > 0) {
            return format!(
                "{} · {}",
                cloud.pod_name,
                koru_i18n::fill(t(lang, Words::CloudPodsStateQueued), &[&pos.to_string()])
            );
        }
        if working {
            return format!(
                "{} · {}",
                cloud.pod_name,
                t(lang, Words::CloudPodsStateWorking)
            );
        }
        if bot
            .summary
            .as_ref()
            .is_some_and(|s| s.open_requests > 0 || s.failed_starts > 0)
        {
            return caption(bot, lang);
        }
        cloud.pod_name.clone()
    };
    match movement {
        Some(Badge::Cloud) => "Moving to cloud…".into(),
        Some(Badge::UpgradeToDesktop) => "Upgrading to desktop…".into(),
        Some(Badge::DowngradeToLight) => "Downgrading to light…".into(),
        Some(Badge::Local) => "Moving to this device…".into(),
        Some(Badge::SignIn) => "Sign-in needed".into(),
        Some(Badge::Checking) => "Checking connection…".into(),
        Some(Badge::Reconnecting) => "Reconnecting to cloud…".into(),
        Some(Badge::Disconnected) => "Cloud connection lost".into(),
        Some(Badge::Ready | Badge::Desktop) => {
            if let Some(cloud) = cloud {
                return quiet_pod_status(cloud);
            }
            let recent = caption(bot, lang);
            if recent.is_empty() {
                "Running in the cloud".into()
            } else {
                recent
            }
        }
        None => {
            if let Some(cloud) = cloud {
                return quiet_pod_status(cloud);
            }
            caption(bot, lang)
        }
    }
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
