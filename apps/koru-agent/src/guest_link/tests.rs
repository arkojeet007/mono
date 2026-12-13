// SPDX-License-Identifier: MPL-2.0
use super::*;
use ed25519_dalek::{Signer, SigningKey};

fn registration(key: &SigningKey) -> Registration {
    let public = key.verifying_key().to_bytes();
    let mut proof = format!(
        "koru-connect-v1/{}/1/{}/",
        Uuid::from_u128(1),
        Uuid::from_u128(2)
    )
    .into_bytes();
    proof.extend_from_slice(&public);
    proof.extend_from_slice(&[3; 32]);
    Registration {
        allocation: Uuid::from_u128(1),
        generation: 1,
        bot: Uuid::from_u128(2),
        key: public,
        signature: key.sign(&proof).to_bytes().to_vec(),
    }
}

#[test]
fn binds_challenge_allocation_and_generation() {
    let key = SigningKey::from_bytes(&[5; 32]);
    assert!(Link::register(&[4; 32], registration(&key)).is_err());
    let mut stale = registration(&key);
    stale.generation = 2;
    assert!(Link::register(&[3; 32], stale).is_err());
    let mut wrong = registration(&key);
    wrong.allocation = Uuid::from_u128(4);
    assert!(Link::register(&[3; 32], wrong).is_err());
}

#[test]
fn only_accepts_one_signed_history_reply_to_the_outstanding_message() {
    let key = SigningKey::from_bytes(&[5; 32]);
    let mut link = Link::register(&[3; 32], registration(&key)).unwrap();
    let envelope = link.send("one".into()).unwrap();
    assert!(envelope.thread.is_none());
    assert!(link.send("duplicate".into()).is_err());
    let thread = Uuid::from_u128(9);
    let payload =
        json!({"bot":link.bot,"request":envelope.id,"thread":thread,"sequence":2,"answer":"first"});
    let apply = |link: &mut Link, payload: Value| {
        let p = payload.to_string();
        link.published(&p, &key.sign(p.as_bytes()).to_bytes())
    };
    for (field, value) in [
        ("answer", json!(" ")),
        ("bot", json!(thread)),
        ("request", json!(thread)),
    ] {
        let mut invalid = payload.clone();
        invalid[field] = value;
        assert!(apply(&mut link, invalid).is_err());
    }
    assert!(link.published(&payload.to_string(), &[0; 64]).is_err());
    assert_eq!(apply(&mut link, payload.clone()).unwrap(), "first");
    assert!(apply(&mut link, payload.clone()).is_err());
    let next = link.send("second".into()).unwrap();
    assert_eq!(next.thread, Some(thread));
    let mut stale = payload;
    stale["request"] = json!(next.id);
    assert!(apply(&mut link, stale.clone()).is_err());
    stale["sequence"] = json!(4);
    stale["thread"] = json!(Uuid::from_u128(7));
    assert!(apply(&mut link, stale).is_err());
}
