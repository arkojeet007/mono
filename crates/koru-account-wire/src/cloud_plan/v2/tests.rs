// SPDX-License-Identifier: MPL-2.0
use super::*;
use serde_json::{Value, json};

fn free() -> Value {
    json!({
        "contract": "cloud-plan-v2",
        "revision": "42",
        "policy_revision": "3",
        "evaluated_at_millis": "1794528000000",
        "valid_until_millis": null,
        "policy": serde_json::to_value(PolicyV1::try_from(&CloudPlanPolicy::fake_free()).unwrap()).unwrap(),
        "usage": {
            "state": "known",
            "reason": null,
            "algorithm": "files-plain-v0",
            "generation": "11111111-1111-4111-8111-111111111111",
            "stored_bytes": "400000000",
            "reserved_bytes": "100000000",
            "total_bytes": "1000000000",
            "headroom_bytes": "500000000"
        },
        "assistant_calls": {
            "used": "37",
            "limit": "500",
            "resets_at_millis": "1794614400000"
        }
    })
}

fn decode(value: Value) -> Result<CloudPlanResponseV2, serde_json::Error> {
    serde_json::from_value(value)
}

#[test]
fn a_free_plan_round_trips_with_stored_and_reserved_apart() {
    let response = decode(free()).unwrap();
    assert_eq!(
        response.usage.stored_bytes,
        Some(Decimal::new(400_000_000).unwrap())
    );
    assert_eq!(
        response.usage.reserved_bytes,
        Some(Decimal::new(100_000_000).unwrap())
    );
    assert_eq!(serde_json::to_value(&response).unwrap(), free());
    // Both algorithms are accepted from the start.
    let mut documents = free();
    documents["usage"]["algorithm"] = json!("files-and-documents-v1");
    assert_eq!(
        decode(documents).unwrap().usage.algorithm,
        StorageAlgorithm::FilesAndDocumentsV1
    );
}

#[test]
fn headroom_is_derived_once_and_never_below_zero() {
    let mut wrong = free();
    wrong["usage"]["headroom_bytes"] = json!("600000000");
    assert!(decode(wrong).is_err());
    let mut over = free();
    over["usage"]["stored_bytes"] = json!("1100000000");
    over["usage"]["headroom_bytes"] = json!("0");
    decode(over).unwrap();
    assert_eq!(
        headroom(
            Some(Decimal::new(10).unwrap()),
            Decimal::new(i64::MAX).unwrap(),
            Decimal::new(i64::MAX).unwrap()
        ),
        Some(Decimal::new(0).unwrap())
    );
}

#[test]
fn assistant_calls_are_free_only_and_never_shown_over_the_limit() {
    let mut missing = free();
    missing["assistant_calls"] = Value::Null;
    assert!(decode(missing).is_err(), "Free always carries the count");
    let mut over = free();
    over["assistant_calls"]["used"] = json!("501");
    assert!(decode(over).is_err());
    let mut stale = free();
    stale["assistant_calls"]["resets_at_millis"] = json!("1794528000000");
    assert!(decode(stale).is_err());
    let mut plus = free();
    plus["policy"]["tier"] = json!("plus");
    assert!(decode(plus).is_err(), "Plus never carries a count");
}

#[test]
fn unknown_fields_and_future_algorithms_fail_decoding() {
    let mut extra = free();
    extra["usage"]["files_bytes"] = json!("1");
    assert!(decode(extra).is_err());
    let mut future = free();
    future["usage"]["algorithm"] = json!("files-and-documents-v2");
    assert!(decode(future).is_err());
    let mut v1 = free();
    v1["contract"] = json!("cloud-plan-v1");
    assert!(decode(v1).is_err());
}
