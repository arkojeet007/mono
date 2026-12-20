// SPDX-License-Identifier: MPL-2.0

//! What a typed date stores.

use koru_core::time::{DateOnly, FloatingDateTime, Temporal};
use koru_when::When;

use crate::SystemZone;

/// What a phrase resolved to, in the model's own types: field for field
/// [`koru_when::When`].
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum Parsed {
    /// A day: `friday`, `aug 31`, `in 3d`, `10/28`.
    Date(DateOnly),
    /// A wall-clock reading: `tomorrow 9am`, `in 90m`, `+4h`. Floating — it
    /// says nothing about where the person is, and the commit is what decides.
    Floating(FloatingDateTime),
}

impl From<When> for Parsed {
    fn from(when: When) -> Self {
        match when {
            When::Date(day) => Self::Date(DateOnly::new(day)),
            When::Wall(wall) => Self::Floating(FloatingDateTime::new(wall)),
        }
    }
}

/// **What a parsed phrase stores.** A day stays a calendar date; a wall clock
/// crosses the zone seam and becomes the shared instant collaborators can
/// agree on ([ADR-206]).
///
/// One function, every caller — the editor's `/due`, the Tasks page, the
/// launcher — because two surfaces that each resolved a zone of their own would
/// store two deadlines for one phrase and both would look right.
///
/// [ADR-206]: ../../../../docs/decisions/ADR-201-225.md#adr-206-timemodel--koru-has-three-temporal-types-not-one-with-a-nullable-timezone
pub fn to_temporal(parsed: Parsed) -> Temporal {
    to_temporal_in(parsed, &SystemZone::detect())
}

/// [`to_temporal`] with the zone in hand.
pub fn to_temporal_in(parsed: Parsed, zone: &SystemZone) -> Temporal {
    match parsed {
        Parsed::Date(day) => Temporal::Date(day),
        Parsed::Floating(wall) => Temporal::Zoned(zone.resolve_for_shared(None, wall)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use koru_core::time::TimeZoneName;

    #[test]
    fn a_day_stays_a_day_and_a_clock_becomes_an_instant_in_its_zone() {
        let day = chrono::NaiveDate::from_ymd_opt(2026, 8, 30).unwrap();
        let zone =
            SystemZone::from_name(&TimeZoneName::parse("America/New_York").unwrap()).unwrap();
        assert_eq!(
            to_temporal_in(When::Date(day).into(), &zone),
            Temporal::Date(DateOnly::new(day))
        );
        let five = day.and_hms_opt(17, 0, 0).unwrap();
        let Temporal::Zoned(stored) = to_temporal_in(When::Wall(five).into(), &zone) else {
            panic!("a clock is stored as an instant");
        };
        assert_eq!(stored.zone().as_str(), "America/New_York");
        let utc = day.and_hms_opt(21, 0, 0).unwrap().and_utc();
        assert_eq!(stored.instant_ms(), utc.timestamp_millis());
    }
}
