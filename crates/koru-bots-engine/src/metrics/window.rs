// SPDX-License-Identifier: MPL-2.0
use super::*;
use chrono::{Days, NaiveDate};
use koru_time_zone::{SystemZone, ZoneRules};

pub(super) const DAY: i64 = 86_400_000;

pub(super) fn resolve(
    zone: &SystemZone,
    range: MetricsRange,
    now: i64,
    first: i64,
) -> Result<ResolvedTimeWindow, Error> {
    if !(0..=253_402_214_399_999).contains(&now) {
        return Err(Error::InvalidRequest);
    }
    if range == MetricsRange::Day {
        return Ok(ResolvedTimeWindow {
            sample_ms: now,
            edges: (0..=24).map(|hour| now - DAY + hour * 3_600_000).collect(),
            displayed_days: 1,
        });
    }
    let today = zone.wall_of(now).date();
    let days = match range {
        MetricsRange::Week => 7,
        MetricsRange::Month => 30,
        _ => 1 + (today - zone.wall_of(first.max(0).min(now)).date()).num_days() as u32,
    };
    let start = today - Days::new((days - 1).into());
    let midnight = |date: NaiveDate| zone.instant_of(date.and_hms_opt(0, 0, 0).unwrap());
    let count = days.min(30);
    let edges = (0..=count)
        .map(|n| midnight(start + Days::new(u64::from(days) * u64::from(n) / u64::from(count))))
        .collect();
    Ok(ResolvedTimeWindow {
        sample_ms: now,
        edges,
        displayed_days: days,
    })
}
