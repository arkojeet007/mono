// SPDX-License-Identifier: MPL-2.0

use super::*;

#[test]
fn page_destination_survives_alongside_earlier_context_in_provider_input() {
    let page = Uuid::new_v4();
    let block = Uuid::new_v4();
    let body = format!("Write our findings under [[koru://doc/{page}#{block}]]");
    let references = vec![
        serde_json::json!({"kind":"document","document_id":page}),
        serde_json::json!({"kind":"document","document_id":Uuid::new_v4()}),
    ];
    let f = Fixture::with_message(body.clone(), references.clone());
    f.run().unwrap();
    let input = f.input(0);
    let content = &input["delivery"]["work"][0]["content"];
    assert_eq!(content["body"], body);
    assert_eq!(content["references"], serde_json::json!(references));
    let instructions = input["context"]["instructions"].as_str().unwrap();
    assert!(instructions.contains("[[koru://doc/<document_id>]]"));
    assert!(instructions.contains("edit it in place"));
    assert!(instructions.contains("Do not create a substitute page"));
}

#[test]
fn assigned_instructions_reach_provider_input_and_refresh_on_resume() {
    let ordinary = Fixture::new();
    ordinary.run().unwrap();
    assert!(
        !ordinary.input(0)["context"]["instructions"]
            .as_str()
            .unwrap()
            .contains(koru_delegate_preamble::ASSIGNED_BUNDLED)
    );

    let f = Fixture::new();
    let source = koru_delegate_preamble::session::Configuration::default().resolve_assigned();
    *f.port.assigned.lock().unwrap() = Some(source);
    f.plan(Plan {
        lost: true,
        ..Default::default()
    });
    assert!(f.run().is_err());
    let first = f.input(0);
    let instructions = first["context"]["instructions"].as_str().unwrap();
    assert!(instructions.starts_with(koru_delegate_preamble::session::BUNDLED));
    assert!(instructions.ends_with(koru_delegate_preamble::ASSIGNED_BUNDLED));

    f.port.assigned.lock().unwrap().as_mut().unwrap().text = "Assigned edit".into();
    f.run().unwrap();
    assert!(
        f.input(1)["context"]["instructions"]
            .as_str()
            .unwrap()
            .ends_with("Assigned edit")
    );
    assert_eq!(f.records.lock().unwrap().starts, [false, true]);
}

#[test]
fn common_edit_changes_context_hash_without_reoffering_a_proven_old_input() {
    let f = Fixture::new();
    f.port.instructions.lock().unwrap().text = "COMMON-BEFORE".into();
    f.plan(Plan {
        lost: true,
        ..Default::default()
    });
    assert!(f.run().is_err());
    let offered = f.port.offers.lock().unwrap()[0].id;
    assert!(
        f.input(0)["context"]["instructions"]
            .as_str()
            .unwrap()
            .starts_with("COMMON-BEFORE\n\n")
    );
    f.port.instructions.lock().unwrap().text = "COMMON-AFTER".into();
    f.run().unwrap();
    let next = f.input(1);
    assert!(
        next["context"]["instructions"]
            .as_str()
            .unwrap()
            .starts_with("COMMON-AFTER\n\n")
    );
    assert!(next["delivery"]["work"].as_array().unwrap().is_empty());
    assert_eq!(next["delivery"]["resume_accepted"][0], offered.to_string());
    assert_eq!(f.records.lock().unwrap().starts, [false, true]);
    // A matching old journal proof settles only the offered old work. It is
    // not proof that the provider received the changed instruction snapshot.
    let state = f
        .database
        .lock()
        .unwrap()
        .latest(f.thread, "scripted")
        .unwrap()
        .unwrap();
    let saved: Saved = serde_json::from_slice(&state.resume_state).unwrap();
    assert_eq!(
        saved.context_delivery,
        Some(f.port.offers.lock().unwrap()[1].id)
    );
}

#[test]
fn common_bytes_are_inside_the_exact_input_proof_and_fallback_uses_a_notice() {
    let f = Fixture::new();
    {
        let mut source = f.port.instructions.lock().unwrap();
        source.text = "  CUSTOM\r\n".into();
        source.notice = Some(koru_delegate_preamble::Notice::Unreadable);
    }
    f.run().unwrap();
    let text = f.records.lock().unwrap().inputs[0].clone();
    assert!(
        f.input(0)["context"]["instructions"]
            .as_str()
            .unwrap()
            .starts_with("  CUSTOM\r\n\n\n")
    );
    let state = f
        .database
        .lock()
        .unwrap()
        .latest(f.thread, "scripted")
        .unwrap()
        .unwrap();
    let saved: Saved = serde_json::from_slice(&state.resume_state).unwrap();
    assert_eq!(
        saved.inputs[0].hash,
        *blake3::hash(text.as_bytes()).as_bytes()
    );
    assert!(
        f.port
            .events
            .lock()
            .unwrap()
            .iter()
            .any(|event| matches!(event, AgentEvent::Notice { .. }))
    );
    assert!(!text.contains("private/prompts"));
}
