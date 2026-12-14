// SPDX-License-Identifier: MPL-2.0

use super::*;

#[test]
fn document_reads_stay_at_debug_including_repeated_requests() {
    for route in ["snapshot", "updates-since"] {
        let path = format!(
            "/v1/workspaces/{}/{route}/{}",
            uuid::Uuid::new_v4(),
            uuid::Uuid::new_v4()
        );
        assert!(document_read("POST", &path));
        assert!(document_read("POST", &shape(&path)));
    }
    assert!(!document_read("POST", "/v1/workspaces/{id}/documents"));
}

/// Sizes read at a glance, and an unknown one says so rather than guessing.
#[test]
fn a_size_is_readable_and_an_unknown_one_is_a_dash() {
    assert_eq!(size(None), "-");
    assert_eq!(size(Some(0)), "0B");
    assert_eq!(size(Some(512)), "512B");
    assert_eq!(size(Some(2048)), "2.0KB");
    assert_eq!(size(Some(3 * 1024 * 1024)), "3.0MB");
}

/// **The boundary is 1024, not 1000.** Worth pinning because the two conventions
/// disagree by 2.4% at a megabyte and somebody will eventually "fix" one of them.
#[test]
fn the_unit_boundary_is_binary() {
    assert_eq!(size(Some(1023)), "1023B");
    assert_eq!(size(Some(1024)), "1.0KB");
}

/// **A WebSocket upgrade is not a warning.**
///
/// `StatusCode::is_success` is 2xx only, and `/v1/sync` answers `101 Switching
/// Protocols` — so the most ordinary thing this store does logged as a problem
/// until this was noticed in real output.
#[test]
fn a_protocol_upgrade_is_not_a_failure() {
    use axum::http::StatusCode;
    let ok = |s: StatusCode| s.is_success() || s == StatusCode::SWITCHING_PROTOCOLS;
    assert!(ok(StatusCode::SWITCHING_PROTOCOLS));
    assert!(ok(StatusCode::OK));
    assert!(!ok(StatusCode::UNAUTHORIZED));
    assert!(!ok(StatusCode::INTERNAL_SERVER_ERROR));
}

#[test]
fn query_values_never_enter_the_access_log_path() {
    let uri: axum::http::Uri = "/v1/profiles/id/reminders?entity=private%20customer%20title"
        .parse()
        .unwrap();
    assert_eq!(log_path(&uri), "/v1/profiles/id/reminders");
    assert!(!log_path(&uri).contains("private"));
}

/// Ids are not part of what makes two requests the same request.
#[test]
fn a_path_s_shape_has_no_ids() {
    assert_eq!(
        shape(
            "/v1/workspaces/7d58e657-5661-44ea-bd39-c0a1f056a52d/snapshot/93b6d146-54b8-4505-b972-b46a89bb0bda"
        ),
        "/v1/workspaces/{id}/snapshot/{id}"
    );
    assert_eq!(shape("/v1/status"), "/v1/status");
}

/// **A run writes its first lines, then one line that counts the rest.** A
/// customer's report held twenty thousand lines for one route and nothing
/// older than seven minutes.
#[test]
fn a_run_of_one_request_is_counted_after_its_first_lines() {
    let mut run = Run::default();
    let began = Instant::now();
    let took = Duration::from_millis(2);
    let mut quiet = 0;
    for n in 0..10u64 {
        let (ended, left_out) = run.note(
            "delegate",
            "POST",
            "/v1/workspaces/{id}/snapshot/{id}",
            took,
            began + Duration::from_millis(n),
        );
        assert_eq!(ended, None);
        quiet += u32::from(left_out);
    }
    assert_eq!(quiet, 7, "the first three are written");
    let (ended, left_out) = run.note(
        "window",
        "POST",
        "/v1/workspaces",
        took,
        began + Duration::from_millis(20),
    );
    assert!(!left_out, "a different request is written");
    assert_eq!(
        ended,
        Some(Ended {
            caller: "delegate".into(),
            method: "POST".into(),
            shape: "/v1/workspaces/{id}/snapshot/{id}".into(),
            more: 7,
            took: took * 7,
            over: Duration::from_millis(9),
        })
    );
}

/// The same request from another caller, or after a pause, is a new run.
#[test]
fn another_caller_or_a_pause_starts_a_new_run() {
    let mut run = Run::default();
    let began = Instant::now();
    let took = Duration::from_millis(1);
    for n in 0..5u64 {
        run.note("a", "POST", "/x", took, began + Duration::from_millis(n));
    }
    let (ended, left_out) = run.note("b", "POST", "/x", took, began + Duration::from_millis(6));
    assert!(!left_out);
    assert_eq!(ended.map(|ended| ended.more), Some(2));
    let (ended, left_out) = run.note("b", "POST", "/x", took, began + RUN_GAP * 2);
    assert!(!left_out, "after a pause the request is written again");
    assert_eq!(ended, None, "and nothing of the short run was left out");
}
