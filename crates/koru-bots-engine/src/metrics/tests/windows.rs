// SPDX-License-Identifier: MPL-2.0
use super::*;
use koru_time_zone::{IanaZoneRules, ZoneRules};
#[test]
fn local_days_cross_both_dst_transitions_and_all_time_is_bounded() {
    let zone = SystemZone::from_name(
        IanaZoneRules::parse("America/New_York")
            .unwrap()
            .canonical_name(),
    )
    .unwrap();
    for (month, day, hours) in [(3, 8, 23), (11, 1, 25)] {
        let sample = zone.instant_of(
            chrono::NaiveDate::from_ymd_opt(2026, month, day)
                .unwrap()
                .and_hms_opt(12, 0, 0)
                .unwrap(),
        );
        let week = window::resolve(&zone, MetricsRange::Week, sample, 0).unwrap();
        assert_eq!(week.edges[7] - week.edges[6], hours * 3_600_000);
        assert_eq!(week.displayed_days, 7);
        let all = window::resolve(&zone, MetricsRange::AllTime, sample, 0).unwrap();
        assert_eq!(all.edges.len(), 31);
        assert_eq!(all.edges.last(), week.edges.last());
    }
}
#[test]
fn rolling_window_is_half_open_and_expires_on_the_next_millisecond() {
    let mut f = Fixture::v8();
    f.upgrade();
    for (end, turns) in [
        (100, 0),
        (101, 6),
        (100 + window::DAY, 6),
        (101 + window::DAY, 0),
    ] {
        let r = MetricsRequest {
            workspace: f.ws,
            scope: MetricsScope::Workspace,
            range: MetricsRange::Day,
            window: end,
            requester_id: Uuid::new_v4(),
            request_seq: 1,
        };
        let o = history(
            &f.db.connection,
            &f.who,
            &r,
            Uuid::nil(),
            0,
            &SystemZone::utc(),
        )
        .unwrap()
        .overview;
        assert_eq!(o.totals.turns, turns);
        assert_eq!(
            o.next_window_expiry_ms,
            (turns == 6).then_some(101 + window::DAY)
        );
    }
}
