// SPDX-License-Identifier: MPL-2.0
use super::*;
fn entry(confirmed: bool) -> Entry {
    Entry {
        reservation: Reservation {
            key: crate::capacity::SessionKey {
                bot: Uuid::new_v4(),
                thread: Uuid::new_v4(),
            },
            session: Uuid::new_v4(),
            assignment: Uuid::new_v4(),
        },
        port: None,
        provenance: None,
        finished: Some((Some(SetupFailure::Provider), confirmed)),
        failure_recorded: false,
        retry: Instant::now(),
    }
}
#[test]
fn a_stop_before_the_first_start_acknowledges_only_an_absent_provider() {
    let current = entry(true);
    let stop = current.reservation;
    let mut calls = 0;
    let mut cancellations = 0;
    let mut run = |stop, entry| {
        stop_reservation(
            stop,
            entry,
            |thread| {
                assert_eq!(thread, current.reservation.key.thread);
                cancellations += 1;
            },
            |command| {
                assert!(matches!(command, Command::Retired {
                reservation, turn: None, stats: None
            } if reservation == current.reservation));
                calls += 1;
                Ok(ControlReply::Done)
            },
        )
        .unwrap();
    };
    run(stop, None);
    run(stop, Some(&current));
    run(
        Reservation {
            assignment: Uuid::new_v4(),
            ..stop
        },
        Some(&current),
    );
    assert_eq!(calls, 1);
    assert_eq!(cancellations, 1);
}

#[test]
fn a_stop_fenced_failure_still_acknowledges_the_exact_retired_assignment() {
    let mut entry = entry(true);
    let expected = entry.reservation;
    let mut calls = 0;
    assert!(
        retire(&mut entry, |command| {
            calls += 1;
            match command {
                Command::SetupFailed { reservation, .. } => {
                    assert_eq!(reservation, expected);
                    Ok(ControlReply::Refused(Error::StaleTurn))
                }
                Command::Retired {
                    reservation,
                    turn,
                    stats,
                } => {
                    assert_eq!(calls, 2);
                    assert_eq!(reservation, expected);
                    assert!(turn.is_none());
                    assert!(stats.is_none());
                    Ok(ControlReply::Done)
                }
                _ => panic!("unexpected command"),
            }
        })
        .unwrap()
    );
    assert_eq!(calls, 2);
}
#[test]
fn unconfirmed_shutdown_never_releases_and_failed_failure_commit_retries() {
    let mut unconfirmed = entry(false);
    assert_eq!(
        retire(&mut unconfirmed, |command| {
            assert!(matches!(command, Command::SetupFailed { .. }));
            Ok(ControlReply::Done)
        })
        .err(),
        Some(Error::EngineUnavailable)
    );
    let mut confirmed = entry(true);
    assert!(
        !retire(&mut confirmed, |command| {
            assert!(matches!(command, Command::SetupFailed { .. }));
            Ok(ControlReply::Refused(Error::StorageUnavailable))
        })
        .unwrap()
    );
    assert!(!confirmed.failure_recorded);
    let mut calls = 0;
    assert!(
        retire(&mut confirmed, |_| {
            calls += 1;
            Ok(ControlReply::Done)
        })
        .unwrap()
    );
    assert_eq!(calls, 2);
}

#[test]
fn provider_auth_required_maps_to_authentication_required_setup_failure() {
    let provider_failure = sessions::Failure::Provider(ProviderFailure {
        code: koru_session_protocol::ErrorCode::ProviderUnavailable,
        stage: ProviderStage::Initialize,
        diagnostic: ProviderDiagnostic::AuthenticationRequired,
        os_code: None,
        version: None,
    });
    assert!(matches!(
        failure(&provider_failure),
        SetupFailure::AuthenticationRequired
    ));
}

#[test]
fn provider_start_failures_preserve_actionable_codes() {
    use ProviderDiagnostic::{HandshakeRejected, ReasoningRejected, Timeout};
    use koru_session_protocol::ErrorCode::{ProviderModelUnavailable, ProviderUnavailable};
    for (code, diagnostic, expected) in [
        (ProviderUnavailable, Timeout, "provider_timeout"),
        (ProviderUnavailable, HandshakeRejected, "provider_handshake"),
        (
            ProviderModelUnavailable,
            HandshakeRejected,
            "model_unavailable",
        ),
        (
            ProviderModelUnavailable,
            ReasoningRejected,
            "reasoning_rejected",
        ),
    ] {
        let error = sessions::Failure::Provider(ProviderFailure::new(
            code,
            ProviderStage::Initialize,
            diagnostic,
        ));
        assert_eq!(serde_json::json!(failure(&error)), expected);
    }
}

#[test]
fn provider_ended_mid_turn_maps_to_run_ended_not_provider_start_failure() {
    assert!(matches!(
        failure(&sessions::Failure::ProviderEnded),
        SetupFailure::RunEnded
    ));
}
