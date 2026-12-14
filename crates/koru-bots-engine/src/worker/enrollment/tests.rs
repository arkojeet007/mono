// SPDX-License-Identifier: MPL-2.0

use super::*;

#[test]
fn fresh_proof_on_the_same_allocation_fences_both_old_bootstraps() {
    let allocation = Uuid::new_v4();
    let bot = Uuid::new_v4();
    let proof = Proof::acknowledged(allocation, bot, &[1; 32]).unwrap();
    let authority = "a".repeat(64);
    let engine = Bootstrap {
        launch_id: proof.engine_id(&authority),
        root: "/data/proof".into(),
        segment: "test".into(),
        authority: authority.clone(),
    };
    // Use the same secret to exercise separation between the two roles.
    let worker = bot_worker::Bootstrap {
        bot,
        incarnation: proof.worker_id(&authority),
        root: engine.root.clone(),
        segment: engine.segment.clone(),
        capability: authority,
    };
    assert_ne!(engine.launch_id, worker.incarnation);
    proof.check_engine(&engine).unwrap();
    proof.check_worker(&worker).unwrap();
    proof.check_current(proof).unwrap();
    for changed in [
        Proof::acknowledged(allocation, bot, &[2; 32]).unwrap(),
        Proof {
            allocation: Uuid::new_v4(),
            ..proof
        },
        Proof {
            bot: Uuid::new_v4(),
            ..proof
        },
    ] {
        assert!(matches!(
            changed.check_engine(&engine),
            Err(Error::Unauthenticated)
        ));
        assert!(matches!(
            changed.check_worker(&worker),
            Err(Error::Unauthenticated)
        ));
        assert!(matches!(
            proof.check_current(changed),
            Err(Error::Unauthenticated)
        ));
    }
    let mut wrong_bot = worker.clone();
    wrong_bot.bot = Uuid::new_v4();
    assert!(proof.check_worker(&wrong_bot).is_err());
    let mut replaced = worker;
    replaced.capability = "b".repeat(64);
    assert!(proof.check_worker(&replaced).is_err());
    replaced.incarnation = proof.worker_id(&replaced.capability);
    proof.check_worker(&replaced).unwrap();
    let mut replaced = engine;
    replaced.authority = "b".repeat(64);
    assert!(proof.check_engine(&replaced).is_err());
}

#[test]
fn missing_identity_is_never_a_valid_session() {
    let id = Uuid::new_v4();
    assert!(Proof::new(Uuid::nil(), id, id).is_err());
    assert!(Proof::new(id, Uuid::nil(), id).is_err());
    assert!(Proof::new(id, id, Uuid::nil()).is_err());
}
