// SPDX-License-Identifier: MPL-2.0
use super::*;

#[test]
fn workspace_thread_reads_keep_the_search_and_full_cursor() {
    use koru_ai_core::bots::{
        queue::Stamp,
        threads::{Cursor, Tab, Threads},
    };
    let stamp = Stamp {
        membership: None,
        engine_boot: Uuid::new_v4(),
        assign_summary_rev: 128,
    };
    let request = Threads {
        include_global: false,
        workspace: koru_ai_core::WorkspaceId::new(),
        tab: Tab::InProgress,
        search: "Research".into(),
        cursor: Some(Cursor {
            stamp,
            activity_ms: 9,
            thread: Uuid::new_v4(),
            selection: Uuid::new_v4(),
        }),
    };
    let bytes = serde_json::to_vec(&Command::Threads(request.clone())).unwrap();
    let Command::Threads(decoded) = serde_json::from_slice(&bytes).unwrap() else {
        panic!()
    };
    assert_eq!(decoded, request);
    let legacy = serde_json::json!({"kind":"reference_summaries","items":[]});
    assert!(matches!(
        serde_json::from_value::<Response>(legacy),
        Ok(Response::ReferenceSummaries { stamp: None, .. })
    ));
}

#[test]
fn routine_cards_preserve_exact_occurrences_and_old_cards_still_decode() {
    let reply = Uuid::new_v4();
    let mut value = serde_json::json!({
        "id":Uuid::new_v4(),"sequence":4,"message":Uuid::new_v4(),"kind":"thread",
        "title":"Weekly digest","thread":Uuid::new_v4(),"bot":Uuid::new_v4(),
        "bot_name":"Scout","workspace":null,"document":null,"messages":45,
        "outputs":3,"state":"active"
    });
    let old: Card = serde_json::from_value(value.clone()).unwrap();
    assert!(old.routine.is_none());
    assert!(old.dispatches.is_empty());
    value["routine"] = serde_json::json!({
        "routine":Uuid::new_v4(),"occurrence":Uuid::new_v4(),"at_ms":60_000,
        "manual":false,"reply":reply,
        "preview":{"message":reply,"markdown":"Actual returned words","truncated":false}
    });
    let card: Card = serde_json::from_value(value.clone()).unwrap();
    let result = card.routine.as_ref().unwrap();
    assert_eq!(result.reply, reply);
    assert_eq!(result.preview.as_ref().unwrap().message.as_uuid(), reply);
    assert_eq!(
        serde_json::to_value(card).unwrap()["routine"],
        value["routine"]
    );
}
