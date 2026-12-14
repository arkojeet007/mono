// SPDX-License-Identifier: MPL-2.0
use super::*;
use serde_json::json;

#[test]
fn worker_result_reaches_both_history_and_the_scoped_report() {
    use crate::{
        messages::Publish,
        routines::{Change, tests::Fixture},
    };
    use koru_ai_core::bots::{MetricsRange, MetricsRequest, MetricsScope};
    let mut f = Fixture::new();
    let row = f.create();
    f.change(
        Change::RunNow {
            bot: f.bot,
            routine: row.id,
            revision: row.revision,
        },
        1000,
    );
    let d = f.claim(&row, 2000);
    let id = d.work[0].id;
    let item = decode(id, frame(id).to_string().as_bytes()).unwrap();
    let (body, stats) = combine(vec![item], 1500).unwrap();
    let request = Publish {
        command: Uuid::new_v4(),
        turn: d.turn,
        body,
        outputs: vec![],
        stats: Some(stats),
    };
    f.db.publish_reply(&request, 3500).unwrap();
    f.db.publish_reply(&request, 3501).unwrap();
    let history = f.db.routine(&f.who, f.bot, row.id, None, 16).unwrap();
    let report = history.occurrences[0].run.as_ref().unwrap();
    assert_eq!(report.active_ms, Some(1500));
    assert_eq!(report.requested_model.as_deref(), Some("default-test"));
    let req = MetricsRequest {
        workspace: koru_ai_core::WorkspaceId::from_uuid(row.access.workspace.as_uuid()),
        scope: MetricsScope::Routine(koru_delegate_core::ScheduleId::from_uuid(row.id)),
        range: MetricsRange::Month,
        window: 10000,
        requester_id: Uuid::new_v4(),
        request_seq: 1,
    };
    let overview = crate::metrics::history(
        &f.db.connection,
        &f.who,
        &req,
        Uuid::nil(),
        1,
        &koru_time_zone::SystemZone::utc(),
    )
    .unwrap()
    .overview;
    assert_eq!(overview.scope_title.as_deref(), Some("Briefing"));
    assert_eq!(
        (
            overview.totals.turns,
            overview.totals.tokens,
            overview.totals.active_ms
        ),
        (1, 120, 1500)
    );
    assert_eq!(
        (
            overview.mix.uncached_input,
            overview.mix.cache_read,
            overview.mix.output_non_reasoning,
            overview.mix.reasoning
        ),
        (60, 40, 15, 5)
    );
    assert_eq!((overview.api_ms, overview.model_calls), (800, 2));
    let tool = &overview.tool_details[2]["koru-browser/browser_click"];
    assert_eq!(
        (
            tool.duration_ms,
            tool.request_bytes.calls,
            tool.request_bytes.total,
            tool.result_bytes.total
        ),
        (250, 1, 0, 17)
    );
}

fn frame(id: Uuid) -> serde_json::Value {
    json!({"work":id,"reply":"ok","requested_model":"default-test",
        "usage":{"input_tokens":100,"cached_input_tokens":40,"cached_input":"included",
          "output_tokens":20,"reasoning_tokens":5,"model_calls":2,"api_duration_ms":800,
          "model":"grok-test"},"context_usage":[234,4096],
        "tools":[{"label":"mcp__koru-browser__browser_click","kind":"mcp_tool",
          "ms":250,"request_bytes":0,"result_bytes":17,"succeeded":true}],"tools_more":0})
}

#[test]
fn bounded_reply_for_the_claimed_item_only() {
    let id = Uuid::new_v4();
    let mut f = frame(id);
    assert!(decode(Uuid::new_v4(), f.to_string().as_bytes()).is_err());
    assert!(decode(id, &vec![b' '; LIMIT + 1]).is_err());
    for (path, value) in [
        ("/reply", json!(" ")),
        ("/reply", json!("é".repeat(8200))),
        ("/usage/cached_input_tokens", json!(101)),
        ("/tools/0/label", json!("Read private path")),
        ("/tools/0/ms", json!(-1)),
        ("/context_usage", json!([1, 0])),
    ] {
        let mut invalid = f.clone();
        *invalid.pointer_mut(path).unwrap() = value;
        assert!(
            decode(id, invalid.to_string().as_bytes()).is_err(),
            "{path}"
        );
    }
    f["tools"] = json!(vec![f["tools"][0].clone(); 257]);
    assert!(decode(id, f.to_string().as_bytes()).is_err());
}

#[test]
fn optional_names_cannot_cancel_success_or_carry_private_fields() {
    let id = Uuid::new_v4();
    let mut f = frame(id);
    f["requested_model"] = json!("model:high");
    f["usage"]["model"] = json!("bad/name/extra");
    f["tools"][0]["label"] = json!("mcp__treg__my_tools");
    f["reply"] = json!("x".repeat(16384));
    let mut item = decode(id, f.to_string().as_bytes()).unwrap();
    assert!(item.1.requested_model.is_none());
    assert!(item.1.usage.as_ref().unwrap().model.is_none());
    item.0.push_str("\nSaved in Routines/result.txt");
    assert!(combine(vec![item.clone(), item], 1500).is_some());
    for path in ["/usage", "/tools/0"] {
        let mut bad = f.clone();
        bad.pointer_mut(path).unwrap()["rawInput"] = json!("private");
        assert!(decode(id, bad.to_string().as_bytes()).is_err());
    }
}

#[test]
fn disjoint_items_one_clock_and_ordered_tools() {
    let id = Uuid::new_v4();
    let item = decode(id, frame(id).to_string().as_bytes()).unwrap();
    let (body, s) = combine(vec![item.clone(), item.clone()], 1500).unwrap();
    assert_eq!(body, "ok\nok");
    assert_eq!(s.active_ms, 1500);
    let u = s.usage.unwrap();
    assert_eq!(
        (u.input_tokens, u.cached_input_tokens, u.model_calls),
        (Some(200), Some(80), Some(4))
    );
    assert_eq!(s.tools[0].request_bytes, Some(0));
    assert_eq!(s.tools[1].result_bytes, Some(17));
    let (_, s) = combine(vec![item.clone(); 257], 70000).unwrap();
    assert_eq!((s.tools.len(), s.tools_more), (MAX_TOOL_TIMES, 1));
    let (_, s) = combine(vec![item, ("ok".into(), RunStats::default())], 1500).unwrap();
    assert!(s.usage.is_none());
    assert_eq!(s.tools.len(), 1);
    assert!(s.requested_model.is_none());
}
