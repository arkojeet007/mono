// SPDX-License-Identifier: MPL-2.0
use super::*;
use serde_json::json;

#[test]
fn clear_boundaries_preserve_the_old_command_and_fail_closed_on_a_lenient_gateway() {
    #[derive(serde::Deserialize)]
    struct Older {
        through_ms: i64,
    }
    let mut request =
        json!({"kind":"clear_reviews","id":Uuid::new_v4(),"bot":Uuid::new_v4(),"through_ms":42});
    let command: Command = serde_json::from_value(request.clone()).unwrap();
    let encoded = serde_json::to_value(command).unwrap();
    assert_eq!(encoded, request);
    assert_eq!(
        serde_json::from_value::<Older>(encoded).unwrap().through_ms,
        42
    );
    request.as_object_mut().unwrap().remove("through_ms");
    request["through_sequence"] = json!(13);
    request["routine"] = json!(Uuid::new_v4());
    let command: Command = serde_json::from_value(request.clone()).unwrap();
    let encoded = serde_json::to_value(command).unwrap();
    assert_eq!(encoded, request);
    assert!(serde_json::from_value::<Older>(encoded).is_err());
}

#[test]
fn save_and_retry_keep_legacy_bytes_unless_bound_to_a_card() {
    let mut save = json!({"kind":"save_review","id":Uuid::new_v4(),"bot":Uuid::new_v4(),
        "occurrence":Uuid::new_v4(),"title":"Report","document":Uuid::new_v4()});
    let mut retry =
        json!({"kind":"retry","id":Uuid::new_v4(),"thread":Uuid::new_v4(),"turn":Uuid::new_v4()});
    for marked in [false, true] {
        if marked {
            save["from_card"] = json!(true);
            retry["expected_generation"] = json!(7);
        }
        let command: Command = serde_json::from_value(save.clone()).unwrap();
        assert_eq!(serde_json::to_value(command).unwrap(), save);
        let command: crate::bot_threads::Command = serde_json::from_value(retry.clone()).unwrap();
        assert_eq!(serde_json::to_value(command).unwrap(), retry);
    }
}

#[test]
fn queue_requests_and_marked_send_keep_ordinary_send_bytes() {
    let workspace = Uuid::new_v4();
    for request in [
        json!({"kind":"waiting","workspace":workspace,"cursor":null,"filter":null}),
        json!({"kind":"waiting_cards","workspace":workspace,"cursor":null,"filter":null,"start":{"question":Uuid::new_v4()}}),
        json!({"kind":"marks","workspace":workspace,"cursor":null,"groups":[null,Uuid::new_v4()]}),
        json!({"kind":"set_importance","id":Uuid::new_v4(),"bot":Uuid::new_v4(),"routine":Uuid::new_v4(),"level":"high"}),
        json!({"kind":"importance_support","bot":Uuid::new_v4()}),
        json!({"kind":"history_days","workspace":workspace,"boundaries_ms":[0,23,48]}),
        json!({"kind":"handled","workspace":workspace,"start_ms":23,"end_ms":48,"section":"cleared","cursor":null}),
    ] {
        let decoded: Command = serde_json::from_value(request.clone()).unwrap();
        assert_eq!(serde_json::to_value(decoded).unwrap(), request);
    }
    let mut request = json!({"kind":"send","id":Uuid::new_v4(),"bot":Uuid::new_v4(),"thread":Uuid::new_v4(),
        "body":"Reply","in_reply_to":Uuid::new_v4(),"attachments":[],"references":[]});
    for marked in [false, true] {
        if marked {
            request["from_card"] = json!({"workspace":workspace,"occurrence":Uuid::new_v4()});
        }
        let decoded: crate::bot_threads::Command = serde_json::from_value(request.clone()).unwrap();
        assert_eq!(serde_json::to_value(decoded).unwrap(), request);
    }
}

#[test]
fn reviews_accepts_older_requests_and_keeps_the_selected_thread() {
    let mut request = json!({"kind":"reviews","bot":Uuid::new_v4(),"before":null});
    let old: Command = serde_json::from_value(request.clone()).unwrap();
    assert_eq!(serde_json::to_value(old).unwrap(), request);
    let chat = ChatId::from_uuid(Uuid::new_v4());
    request["thread"] = json!(chat);
    let current: Command = serde_json::from_value(request.clone()).unwrap();
    assert_eq!(serde_json::to_value(&current).unwrap(), request);
    assert!(matches!(current, Command::Reviews {thread: Some(id), ..} if id == chat));
}

#[test]
fn review_pages_round_trip_assignment_sources_and_omit_them_on_older_items() {
    let turn = Uuid::new_v4();
    let mut page = json!({
        "bot":Uuid::new_v4(),"count":1,"items":[{
            "occurrence":turn,"routine":Uuid::nil(),"name":"Research",
            "card":Uuid::nil(),"reply":Uuid::nil(),"published_at_ms":42,
            "review":"failed_start","preview":"","truncated":false,"revision":0,
            "failed_start":{"turn":turn,"generation":1,"thread":Uuid::new_v4(),"reason":"provider"}
        }],"next":null
    });
    let old: ReviewPage = serde_json::from_value(page.clone()).unwrap();
    assert!(old.items[0].assignment_origin.is_none());
    assert_eq!(serde_json::to_value(old).unwrap(), page);

    let origin = AssignmentOrigin {
        entity_kind: "task".into(),
        workspace_id: Uuid::new_v4(),
        document_id: Some(Uuid::new_v4()),
        node_id: Some(Uuid::new_v4()),
        title_snapshot: "Source".into(),
    };
    page["items"][0]["assignment_origin"] = json!(origin);
    let current: ReviewPage = serde_json::from_value(page.clone()).unwrap();
    assert_eq!(current.items[0].assignment_origin.as_ref(), Some(&origin));
    assert_eq!(serde_json::to_value(current).unwrap(), page);
}
