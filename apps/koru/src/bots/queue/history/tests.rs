// SPDX-License-Identifier: MPL-2.0
use super::*;

#[test]
fn local_days_are_half_open_and_midnight_tracks_both_clock_changes() {
    let zone = koru_time_zone::IanaZoneRules::parse("America/New_York").unwrap();
    for (month, day, hours) in [(3, 8, 23), (11, 1, 25)] {
        let date = Day::from_ymd_opt(2026, month, day).unwrap();
        let start = midnight(&zone, date);
        let next = midnight(&zone, date.succ_opt().unwrap());
        assert_eq!(next - start, hours * 3_600_000);
        assert_eq!(zone.wall_of(start - 1).date(), date.pred_opt().unwrap());
        assert_eq!(zone.wall_of(next - 1).date(), date);
        let boundaries = month_boundaries(&zone, date);
        assert_eq!(boundaries[day as usize - 1..=day as usize], [start, next]);
        let mut h = History::new(date);
        h.expanded = true;
        h.calendar = Some(date);
        assert!(!h.at(date));
        assert!(h.at(date.succ_opt().unwrap()));
        assert_eq!(h.day, h.today);
        assert!(h.calendar.is_none());
        h.choose(date);
        assert!(h.at(dates::shift_days(date, 2)));
        assert_eq!(h.day, date);
    }
}
