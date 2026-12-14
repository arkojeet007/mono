// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::person::cards;

fn make_side_thread(f: &mut Fixture, title: &str, at: i64) -> Thread {
    serde_json::from_value(
        change::apply(
            &mut f.db,
            &f.who,
            Uuid::new_v4(),
            &Change::Conversation {
                bot: f.bot.id,
                title: title.into(),
            },
            at,
        )
        .unwrap()
        .answer,
    )
    .unwrap()
}

#[test]
fn cards_read_paginates_interleaved_threads_and_outputs_and_resolves_fallback_sequences() {
    let mut f = Fixture::new();
    let main = f.bot.main_thread;
    let side = make_side_thread(&mut f, "Side thread", 10);

    // Two messages on main at timestamps 100 (seq 1) and 300 (seq 2).
    let m1 =
        f.db.accept_message(
            &f.who,
            &messages::Envelope {
                mentions: Vec::new(),
                id: Uuid::new_v4(),
                to: f.bot.id,
                thread: Some(main),
                in_reply_to: None,
                body: "first".into(),
                attachments: vec![],
                references: vec![],
                deadline_ms: None,
                reply_to: messages::ReplyTo::Thread,
            },
            100,
        )
        .unwrap()
        .answer
        .message;
    let m2 =
        f.db.accept_message(
            &f.who,
            &messages::Envelope {
                mentions: Vec::new(),
                id: Uuid::new_v4(),
                to: f.bot.id,
                thread: Some(main),
                in_reply_to: None,
                body: "second".into(),
                attachments: vec![],
                references: vec![],
                deadline_ms: None,
                reply_to: messages::ReplyTo::Thread,
            },
            300,
        )
        .unwrap()
        .answer
        .message;
    let seq_of = |msg_id: Uuid| -> u64 {
        f.db.connection
            .query_row(
                "SELECT sequence FROM messages WHERE id=?1",
                [msg_id.to_string()],
                |r| r.get(0),
            )
            .unwrap()
    };
    let seq_m1 = seq_of(m1);
    let seq_m2 = seq_of(m2);
    let seq_side_card: u64 =
        f.db.connection
            .query_row(
                "SELECT MAX(sequence) FROM messages WHERE thread=?1 AND accepted_at_ms <= 10",
                [main.to_string()],
                |r| r.get(0),
            )
            .unwrap();

    // Four messages on side at timestamps 5 (before any main message), 50 (after side card),
    // 200 (between m1 and m2), and 400 (after m2), each producing an output.
    let mut expected_fallback: std::collections::HashMap<String, u64> =
        std::collections::HashMap::new();
    let mut expected_ids: Vec<String> =
        f.db.connection
            .prepare("SELECT id FROM messages WHERE thread=?1 AND kind='thread_reference'")
            .unwrap()
            .query_map([main.to_string()], |r| r.get(0))
            .unwrap()
            .collect::<Result<Vec<String>, _>>()
            .unwrap();
    for (ts, expected_seq) in [
        (5i64, 0u64),
        (50, seq_side_card),
        (200, seq_m1),
        (400, seq_m2),
    ] {
        let msg =
            f.db.accept_message(
                &f.who,
                &messages::Envelope {
                    mentions: Vec::new(),
                    id: Uuid::new_v4(),
                    to: f.bot.id,
                    thread: Some(side.id),
                    in_reply_to: None,
                    body: format!("side at {ts}"),
                    attachments: vec![],
                    references: vec![],
                    deadline_ms: None,
                    reply_to: messages::ReplyTo::Thread,
                },
                ts,
            )
            .unwrap()
            .answer
            .message;
        let out_id = Uuid::new_v4();
        let doc_id = Uuid::new_v4();
        let ref_bytes = serde_json::to_vec(&serde_json::json!({
            "workspace": f.bot.definition.access.workspace,
            "document": doc_id,
            "title": format!("Doc {ts}"),
        }))
        .unwrap();
        f.db.connection
            .execute_batch("PRAGMA foreign_keys=OFF")
            .unwrap();
        f.db.connection
            .execute(
                "INSERT INTO outputs(id,message,operation,scope,bot,thread,kind,reference) VALUES(?1,?2,?3,'own',?4,?5,'page',?6)",
                params![
                    out_id.to_string(),
                    msg.to_string(),
                    Uuid::new_v4().to_string(),
                    f.bot.id.to_string(),
                    side.id.to_string(),
                    ref_bytes,
                ],
            )
            .unwrap();
        f.db.connection
            .execute_batch("PRAGMA foreign_keys=ON")
            .unwrap();
        expected_fallback.insert(out_id.to_string(), expected_seq);
        expected_ids.push(out_id.to_string());
    }

    // Insert 66 thread_reference cards on main pointing to `side` so the total
    // exceeds one 64-item page (69 cards total -> 64 on page 1, 5 on page 2).
    for i in 0..66u64 {
        let card_id = Uuid::new_v4();
        let payload = serde_json::to_vec(&serde_json::json!({
            "body": "",
            "attachments": [],
            "references": [{ "thread": side.id }],
        }))
        .unwrap();
        f.db.connection
            .execute(
                "INSERT INTO messages(id,thread,sequence,sender,kind,state,payload,accepted_at_ms) VALUES(?1,?2,?3,?4,'thread_reference','published',?5,?6)",
                params![
                    card_id.to_string(),
                    main.to_string(),
                    100 + i,
                    f.bot.id.to_string(),
                    payload,
                    500 + i as i64,
                ],
            )
            .unwrap();
        expected_ids.push(card_id.to_string());
    }
    expected_ids.sort();

    // Paginate through all cards.
    let mut after = None;
    let mut all_items = Vec::new();
    let mut pages = 0;
    loop {
        pages += 1;
        let page = cards::read(&f.db.connection, &f.who, main, after).unwrap();
        let items = page["items"].as_array().unwrap();
        all_items.extend(items.iter().cloned());
        after = serde_json::from_value(page["next"].clone()).unwrap();
        if after.is_none() {
            break;
        }
    }
    assert_eq!(pages, 2);
    let actual_ids: Vec<String> = all_items
        .iter()
        .map(|v| v["id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(actual_ids, expected_ids);

    // Verify fallback sequences on the three side-thread outputs and batched counts on thread cards.
    for item in &all_items {
        let key = item["id"].as_str().unwrap();
        if let Some(&expected_seq) = expected_fallback.get(key) {
            assert_eq!(item["kind"], "output");
            assert_eq!(
                item["sequence"].as_u64(),
                Some(expected_seq),
                "output {key} sequence mismatch"
            );
        } else {
            assert_eq!(item["kind"], "thread");
            assert_eq!(item["messages"].as_u64(), Some(4));
            assert_eq!(item["outputs"].as_u64(), Some(4));
        }
    }
}
