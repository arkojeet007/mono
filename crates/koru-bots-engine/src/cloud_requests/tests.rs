// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::routines::Change;

#[test]
fn only_known_guest_routine_metrics_follow_the_owner() {
    use koru_ai_core::bots::{MetricsLiveRequest, MetricsScope};
    use koru_delegate_core::{ScheduleId, WorkspaceId};
    let (owner, bot, routine) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    let read = |scope| Command::Read {
        query: Query::MetricsLive(MetricsLiveRequest {
            workspace: WorkspaceId::from_uuid(Uuid::new_v4()),
            scope,
            visible_bots: vec![],
            requester_id: Uuid::new_v4(),
            live_seq: 1,
        }),
    };
    assert_eq!(metrics_routine(&read(MetricsScope::Workspace)), None);
    assert_eq!(
        metrics_routine(&read(MetricsScope::Routine(ScheduleId::from_uuid(routine)))),
        Some(routine)
    );
    for report in [
        serde_json::json!({"items":[{"bot":bot,"id":routine}]}),
        serde_json::json!({"items":[{"routine":routine}]}),
        serde_json::json!({"item":{"routine":routine}}),
        serde_json::json!({"routine":{"id":routine}}),
    ] {
        let mut routes = Destinations::new();
        assert_eq!(routes.bot(owner, routine).unwrap(), None);
        routes.observe(owner, bot, &report);
        assert_eq!(routes.bot(owner, routine).unwrap(), Some(bot));
        assert_eq!(routes.bot(Uuid::new_v4(), routine).unwrap(), None);
        assert_eq!(routes.bot(owner, Uuid::new_v4()).unwrap(), None);
    }
}

#[test]
fn colliding_routine_ids_cannot_redirect_metrics_between_bots() {
    let mut routes = Destinations::new();
    let owner = Uuid::new_v4();
    let (alpha, beta) = (Uuid::new_v4(), Uuid::new_v4());
    let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
    let report = |id| serde_json::json!({"routine":{"id":id}});
    routes.observe(owner, alpha, &report(a));
    routes.observe(owner, beta, &report(b));
    assert_eq!(routes.bot(owner, a).unwrap(), Some(alpha));
    assert_eq!(routes.bot(owner, b).unwrap(), Some(beta));
    routes.observe(owner, beta, &report(a));
    routes.observe(owner, alpha, &report(a));
    assert!(matches!(
        routes.bot(owner, a),
        Err(crate::Error::NotAllowed)
    ));
    assert_eq!(routes.bot(owner, b).unwrap(), Some(beta));
}

#[test]
fn routine_receipts_and_writes_have_the_same_destination() {
    let bot = Uuid::new_v4();
    let id = Uuid::new_v4();
    let action = Change::Enable {
        bot,
        routine: Uuid::new_v4(),
        revision: 2,
        enabled: true,
    };
    let read = |query| Command::Read { query };
    assert_eq!(routine_bot(&read(Query::Bot { bot })), None);
    assert_eq!(
        routine_bot(&read(Query::RoutineReceipt {
            id,
            action: action.clone()
        })),
        Some(bot)
    );
    assert_eq!(routine_bot(&Command::Routine { id, action }), Some(bot));
    assert_eq!(
        routine_bot(&read(Query::Routines {
            bot,
            after: None,
            limit: 16
        })),
        Some(bot)
    );
    assert_eq!(routine_bot(&Command::PurgeBot { bot, id }), None);
}
