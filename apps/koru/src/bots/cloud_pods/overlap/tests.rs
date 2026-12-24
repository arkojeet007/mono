// SPDX-License-Identifier: MPL-2.0

use super::*;
use koru_delegate_core::ScheduleId;

fn routine(bot: &str, name: &str, cron: &str) -> PodRoutine {
    PodRoutine {
        bot_id: BotId::mint(),
        bot_name: bot.into(),
        schedule_id: ScheduleId::mint(),
        routine_name: name.into(),
        recurrence: RecurrenceRule::zoned(cron.parse().unwrap(), "UTC").unwrap(),
    }
}

#[test]
fn detects_peak_24h_overlap_and_computes_queue_estimates() {
    let now_ms = chrono::DateTime::parse_from_rfc3339("2026-01-01T08:00:00Z")
        .unwrap()
        .timestamp_millis();
    let mut list = vec![
        routine("Claudio", "Morning digest", "0 9 * * *"),
        routine("Tres", "Fetch News", "0 9 * * *"),
        routine("Dos", "X trend scan", "0 9 * * *"),
        routine("Agy", "Competitor watch", "0 9 * * *"),
        routine("Koru", "Inbox triage", "0 9 * * *"),
        routine("Scout", "Release watch", "0 9 * * *"),
        routine("Growth", "Metrics sync", "0 9 * * *"),
        routine("Ops", "Health check", "0 9 * * *"),
        // Non-overlapping evening routines must not win over the 8-routine peak.
        routine("Claudio", "Evening wrap", "0 18 * * *"),
        routine("Tres", "Nightly sync", "0 18 * * *"),
    ];
    let warning = detect_overlap(&list, 3, now_ms, &SystemZone::utc(), Lang::En)
        .expect("8 routines at 09:00 exceed 3 active slots");
    assert_eq!(warning.active_limit, 3);
    assert_eq!(warning.routines.len(), 8);
    assert_eq!(
        warning.bucket_ms,
        chrono::DateTime::parse_from_rfc3339("2026-01-01T09:00:00Z")
            .unwrap()
            .timestamp_millis()
    );
    assert!(warning.routines[..3].iter().all(|r| r.wait_label.is_none()));
    assert_eq!(warning.routines[3].wait_label.as_deref(), Some("35s"));
    assert_eq!(warning.routines[6].wait_label.as_deref(), Some("1–3 min"));

    // Raising active limit to 8 clears the overlap warning.
    assert!(detect_overlap(&list, 8, now_ms, &SystemZone::utc(), Lang::En).is_none());

    // Dropping below limit clears the warning.
    list.truncate(3);
    assert!(detect_overlap(&list, 3, now_ms, &SystemZone::utc(), Lang::En).is_none());
}

#[test]
fn capacity_helpers_handle_full_low_disk_desktop_full_and_legacy_pods() {
    let legacy = BotPod {
        id: uuid::Uuid::new_v4().to_string(),
        bots: vec![uuid::Uuid::new_v4().to_string()],
        status: "online".into(),
        name: "Pod Legacy".into(),
        region: "us".into(),
        desktop: true,
        ..Default::default()
    };
    assert_eq!(pod_active_limit(&legacy), DEFAULT_ACTIVE_LIMIT);
    assert!(!pod_is_full(&legacy));
    assert!(!pod_low_disk(&legacy));
    assert!(!pod_desktop_full(&legacy));
    assert_eq!(
        pod_capacity_line(Lang::En, &legacy).as_deref(),
        Some("1 bot")
    );

    let full_pod = BotPod {
        hosted_count: Some(30),
        hosted_limit: Some(30),
        active_limit: Some(3),
        disk_free_mb: Some(3584),
        desktop_count: Some(3),
        desktop_limit: Some(3),
        ..legacy.clone()
    };
    assert!(pod_is_full(&full_pod));
    assert!(pod_desktop_full(&full_pod));
    assert_eq!(
        pod_capacity_line(Lang::En, &full_pod).as_deref(),
        Some("30 of 30 bots · 3 active at once · 3.5 GB free")
    );

    let low_disk = BotPod {
        hosted_count: Some(5),
        hosted_limit: Some(30),
        disk_free_mb: Some(307),
        ..legacy
    };
    assert!(pod_low_disk(&low_disk));
    assert!(pod_is_full(&low_disk));
    assert_eq!(format_disk_gb(307), "0.2 GB");
}
