// SPDX-License-Identifier: MPL-2.0

//! The engine's Cards read already resolves immutable thread_reference rows,
//! including legacy references[0].thread. Keep the pointer's place and target
//! fixed when reading the live display facts. In particular a Routine's latest
//! reply or its document id cannot identify which firing a pointer described.

use super::*;
use koru_ai_core::bots::references::{
    MAX_REFERENCE_TARGETS, ReferenceStatus as Status, ReferenceSummary, ReferenceTarget,
};

pub(crate) type Stamp = (Uuid, u64);

#[derive(Default)]
pub(crate) struct Batch {
    pub stamp: Option<Stamp>,
    pub items: HashMap<Uuid, ReferenceSummary>,
    pub unchanged: bool,
}

fn target(card: &wire::Card) -> Option<ReferenceTarget> {
    if !card.dispatches.is_empty() {
        return None;
    }
    let thread = card.thread?;
    Some(match &card.routine {
        Some(result) => ReferenceTarget::RoutineOccurrence {
            thread,
            occurrence: result.occurrence,
        },
        None => ReferenceTarget::Conversation { thread },
    })
}

pub(crate) fn read(
    cards: &[wire::Card],
    previous: Option<Stamp>,
    stamp: Stamp,
    mut fetch: impl FnMut(Vec<ReferenceTarget>) -> Option<Vec<ReferenceSummary>>,
) -> Batch {
    if previous == Some(stamp) {
        return Batch {
            stamp: Some(stamp),
            unchanged: true,
            ..Default::default()
        };
    }
    let mut result = Batch {
        stamp: Some(stamp),
        ..Default::default()
    };
    for page in cards.chunks(MAX_REFERENCE_TARGETS) {
        let mut targets = Vec::new();
        for target in page.iter().filter_map(target) {
            if !targets.contains(&target) {
                targets.push(target)
            }
        }
        if targets.is_empty() {
            continue;
        }
        let Some(items) = fetch(targets) else {
            return Batch::default();
        };
        for card in page {
            if let Some(item) = items.iter().find(|s| Some(s.target) == target(card)) {
                result.items.insert(card.id, item.clone());
            }
        }
    }
    result
}

pub(super) fn describe(
    card: &wire::Card,
    summary: Option<&ReferenceSummary>,
    lang: koru_i18n::Lang,
) -> (String, String) {
    let routine = card.routine.is_some();
    let mut title = if routine {
        t(lang, Words::AssignRoutine).to_owned()
    } else if summary.is_some_and(|s| s.origin.is_some()) {
        t(lang, Words::AssignTimeline).to_owned()
    } else {
        card.bot_name.clone()
    };
    let subject = summary
        .and_then(|s| s.origin.as_ref())
        .map(|o| o.title_snapshot.as_str())
        .filter(|s| !s.is_empty())
        .or_else(|| summary.map(|s| s.title.as_str()).filter(|s| !s.is_empty()))
        .unwrap_or(&card.title);
    if !subject.is_empty() && subject != title {
        title.push_str(" › ");
        title.push_str(subject)
    }
    let Some(summary) = summary else {
        return (title, t(lang, Words::BotsChildOpenConversation).into());
    };
    let mut detail = t(
        lang,
        match summary.status {
            Status::Working => Words::AiAgentWorking,
            Status::NeedsYou => Words::DelegateRunNeedsYou,
            Status::Replied => Words::AiAgentOutcomeDone,
            Status::Stopped => Words::DelegateRunStopped,
            Status::Failed => Words::AiAgentOutcomeFailed,
            Status::Skipped => Words::BotsRoutineSkippedBusyShort,
            Status::Missed => Words::BotsRoutineMissedShort,
            Status::Idle => Words::BotsChildOpenConversation,
        },
    )
    .to_owned();
    if let Some(ms) = summary.duration_ms {
        let time = koru_i18n::time::elapsed(lang, ms);
        detail.push_str(" · ");
        if summary.status == Status::Working {
            detail.push_str(&time)
        } else {
            detail.push_str(&koru_i18n::fill(t(lang, Words::AssignTook), &[&time]))
        }
    }
    if let Some(artifact) = &summary.primary_artifact
        && !artifact.title.is_empty()
    {
        detail.push_str(" · ");
        detail.push_str(&artifact.title);
    }
    (title, detail)
}

pub(super) fn tree(
    entry: &Row,
    engine: &mut TextEngine,
    faces: &HashMap<Uuid, u8>,
    width: f32,
) -> koru_draw::el::El {
    use koru_draw::el::{Key, Leaf, Length, Role, row, spacer, text};
    use koru_draw::theme::{Ink, Profile, Space, roles};
    let Some(Action::Timeline(bot, name, _)) = &entry.action else {
        unreachable!()
    };
    let label = if &entry.heading == name {
        entry.body.clone()
    } else {
        format!("{} · {}", entry.heading, entry.body)
    };
    let available = (width - 2. * Space::S3.px(Profile::Desktop)).max(1.);
    let id = Key::model(entry.id.as_u128(), "bot-thread");
    let chip = chip::BotChip::bounded(
        engine,
        faces.get(&bot.as_uuid()).copied().unwrap_or_default(),
        name,
        available * 0.4,
    )
    .with_hover_parent(id);
    let remaining = (available - chip.measure(None).0 - Space::S2.px(Profile::Desktop)).max(1.);
    let size = engine
        .simple_layout(&label, role::meta())
        .width()
        .min(remaining);
    row("Bot message thread")
        .pad_y(Space::S1)
        .child(spacer())
        .child(
            row("Timeline reference")
                .gap(Space::S2)
                .items_center()
                .child(koru_draw::el::leaf("Bot identity", chip).decorative())
                .child(
                    text(&label)
                        .role(roles::META)
                        .ink(Ink::Secondary)
                        .w(Length::Runtime(size, "measured timeline reference"))
                        .wrap(),
                )
                .id(id)
                .states(&THREAD_STATES)
                .hit()
                .focusable()
                .action(koru_draw::el::Action::Click)
                .semantics(Role::Button)
                .name_text(format!("{name} · {label}")),
        )
        .child(spacer())
}
