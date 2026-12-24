// SPDX-License-Identifier: MPL-2.0

//! Pure-local Pod capacity helpers and 24-hour routine overlap calculator.
//! Uses `koru_recurrence` directly over synced enabled routines — zero server polling.

use chrono::{Datelike, Timelike};
use koru_agent_wire::BotPod;
use koru_ai_core::bots::BotId;
use koru_delegate_core::ScheduleId;
use koru_i18n::time::{DateTimeParts, LocaleFormat};
use koru_i18n::{Key as Words, Lang, fill, t};
use koru_recurrence::RecurrenceRule;
use koru_time_zone::{SystemZone, ZoneRules};
use std::collections::BTreeMap;

/// Hard free-disk floor before refusing new uploads or flagging a Pod warning.
pub(crate) const LOW_DISK_FLOOR_MB: u32 = 512;
/// Default active concurrency ceiling when a legacy server omits `active_limit`.
pub(crate) const DEFAULT_ACTIVE_LIMIT: usize = 3;
/// 24-hour overlap lookahead window in milliseconds.
const LOOKAHEAD_MS: i64 = 24 * 60 * 60 * 1_000;
/// Cap per-routine firings walked in 24h (1 per minute = 1440).
const MAX_FIRINGS_PER_ROUTINE: usize = 1_440;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PodRoutine {
    pub bot_id: BotId,
    pub bot_name: String,
    pub schedule_id: ScheduleId,
    pub routine_name: String,
    pub recurrence: RecurrenceRule,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OverlappingRoutine {
    pub bot_id: BotId,
    pub bot_name: String,
    pub routine_name: String,
    pub queue_slot: usize,
    /// `None` when this routine fits in the immediate active slots ("Runs first");
    /// otherwise a concise approximate wait (e.g. `"35s"`, `"1–3 min"`).
    pub wait_label: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OverlapWarning {
    pub bucket_ms: i64,
    pub time_label: String,
    pub active_limit: usize,
    pub routines: Vec<OverlappingRoutine>,
}

/// Format megabytes as human-readable GB with 1 decimal (e.g. `3584` -> `"3.5 GB"`).
pub(crate) fn format_disk_gb(mb: u32) -> String {
    let tenths = ((mb as u64) * 10) / 1024;
    format!("{}.{} GB", tenths / 10, tenths % 10)
}

/// Hosted count reported by the server, falling back to `pod.bots.len()`.
pub(crate) fn pod_hosted_count(pod: &BotPod) -> u16 {
    pod.hosted_count.unwrap_or(pod.bots.len() as u16)
}

/// Effective active concurrency limit, defaulting to 3 when omitted.
pub(crate) fn pod_active_limit(pod: &BotPod) -> usize {
    pod.active_limit
        .map(usize::from)
        .filter(|&n| n > 0)
        .unwrap_or(DEFAULT_ACTIVE_LIMIT)
}

/// Whether the Pod is below the 512 MiB free-disk floor.
pub(crate) fn pod_low_disk(pod: &BotPod) -> bool {
    pod.disk_free_mb.is_some_and(|mb| mb < LOW_DISK_FLOOR_MB)
}

/// Whether the Pod cannot accept additional bots due to hosted cap, low disk, or `full` status.
pub(crate) fn pod_is_full(pod: &BotPod) -> bool {
    pod.status == "full"
        || pod
            .hosted_limit
            .is_some_and(|limit| pod_hosted_count(pod) >= limit)
        || pod_low_disk(pod)
}

/// Whether Desktop browser slots on this Pod are unavailable/full.
pub(crate) fn pod_desktop_full(pod: &BotPod) -> bool {
    !pod.desktop
        || pod
            .desktop_limit
            .is_some_and(|limit| pod.desktop_count.unwrap_or(0) >= limit)
}

/// Concise localized capacity line matching Frame `01`:
/// `"5 of 30 bots · 3 active at once · 3.5 GB free"`, degrading gracefully on legacy APIs.
pub(crate) fn pod_capacity_line(lang: Lang, pod: &BotPod) -> Option<String> {
    let mut parts = Vec::new();
    let hosted = pod_hosted_count(pod);
    if let Some(limit) = pod.hosted_limit {
        parts.push(fill(
            t(lang, Words::CloudPodsHostedOfLimit),
            &[&hosted.to_string(), &limit.to_string()],
        ));
    } else if hosted == 1 {
        parts.push(t(lang, Words::CloudPodsHostedCountOne).to_owned());
    } else if hosted > 1 {
        parts.push(fill(
            t(lang, Words::CloudPodsHostedCount),
            &[&hosted.to_string()],
        ));
    }
    if let Some(active) = pod.active_limit {
        parts.push(fill(
            t(lang, Words::CloudPodsActiveAtOnce),
            &[&active.to_string()],
        ));
    }
    if let Some(free_mb) = pod.disk_free_mb {
        parts.push(fill(
            t(lang, Words::CloudPodsDiskFree),
            &[&format_disk_gb(free_mb)],
        ));
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// Find the peak 1-minute bucket over the next 24 hours whose concurrent
/// enabled routines exceed `active_limit`.
pub(crate) fn detect_overlap(
    routines: &[PodRoutine],
    active_limit: usize,
    now_ms: i64,
    zone: &SystemZone,
    lang: Lang,
) -> Option<OverlapWarning> {
    let limit = active_limit.max(1);
    if routines.len() <= limit {
        return None;
    }
    let end_ms = now_ms.saturating_add(LOOKAHEAD_MS);
    let mut buckets: BTreeMap<i64, Vec<&PodRoutine>> = BTreeMap::new();
    for routine in routines {
        let mut cursor = now_ms.saturating_sub(1);
        for _ in 0..MAX_FIRINGS_PER_ROUTINE {
            let Ok(Some(next)) = routine.recurrence.next_after(cursor, zone) else {
                break;
            };
            let instant = next.instant_ms();
            if instant >= end_ms {
                break;
            }
            let bucket = (instant / 60_000) * 60_000;
            buckets.entry(bucket).or_default().push(routine);
            cursor = instant;
        }
    }
    // Highest concurrent count wins; ties break by earliest upcoming minute.
    let (bucket_ms, mut entries) = buckets
        .into_iter()
        .filter(|(_, list)| list.len() > limit)
        .max_by(|(t_a, a), (t_b, b)| a.len().cmp(&b.len()).then_with(|| t_b.cmp(t_a)))?;

    entries.sort_by(|a, b| {
        a.bot_name
            .cmp(&b.bot_name)
            .then_with(|| a.routine_name.cmp(&b.routine_name))
            .then_with(|| a.schedule_id.as_uuid().cmp(&b.schedule_id.as_uuid()))
    });

    let wall = zone.wall_of(bucket_ms);
    let parts = DateTimeParts {
        year: wall.year(),
        month: wall.month() as u8,
        day: wall.day() as u8,
        hour: wall.hour() as u8,
        minute: wall.minute() as u8,
        second: 0,
    };
    let time_label = LocaleFormat::for_system(Some(lang.tag()), None).time_input(parts);

    let overlapping = entries
        .into_iter()
        .enumerate()
        .map(|(slot, r)| {
            let wait_label = if slot < limit {
                None
            } else {
                let wave = slot / limit;
                let secs = wave * 35;
                if secs < 60 {
                    Some(format!("{secs}s"))
                } else {
                    let lo = (secs / 60).max(1);
                    let hi = lo + 2;
                    Some(format!("{lo}\u{2013}{hi} min"))
                }
            };
            OverlappingRoutine {
                bot_id: r.bot_id,
                bot_name: r.bot_name.clone(),
                routine_name: r.routine_name.clone(),
                queue_slot: slot,
                wait_label,
            }
        })
        .collect();

    Some(OverlapWarning {
        bucket_ms,
        time_label,
        active_limit: limit,
        routines: overlapping,
    })
}

#[cfg(test)]
mod tests;
