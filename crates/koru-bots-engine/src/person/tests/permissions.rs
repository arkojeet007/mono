// SPDX-License-Identifier: MPL-2.0
use super::*;

#[test]
fn permissions_preserve_omitted_switch_and_exact_control_receipt_survives_answer_retention() {
    let mut f = Fixture::new();
    let request = Uuid::new_v4();
    let page = Uuid::new_v4();
    let action = Change::Permissions {
        bot: f.bot.id,
        revision: 1,
        policy_revision: 1,
        access: koru_delegate_core::BotAccess::Workspace,
        selected_pages: vec![page],
        connections: None,
        may_ask: Some(false),
    };
    let first = change::apply(&mut f.db, &f.who, request, &action, 2).unwrap();
    assert_eq!(first.answer["policy_revision"], 2);
    assert_eq!(first.answer["may_ask"], false);
    let later = f.change(Change::Permissions {
        bot: f.bot.id,
        revision: 2,
        policy_revision: 2,
        access: koru_delegate_core::BotAccess::Default,
        selected_pages: vec![],
        connections: Some(Default::default()),
        may_ask: None,
    });
    assert_eq!(later["may_ask"], false);
    assert_eq!(later["policy_revision"], 3);
    assert_eq!(
        change::apply(&mut f.db, &f.who, request, &action, 4)
            .unwrap()
            .answer,
        first.answer
    );
    let mut changed = action.clone();
    if let Change::Permissions { may_ask, .. } = &mut changed {
        *may_ask = None;
    }
    assert_eq!(
        change::apply(&mut f.db, &f.who, request, &changed, 4).err(),
        Some(Error::Conflict)
    );
    let read_control = |db: &Database, who: &Person| {
        read::query(
            db,
            who,
            Query::ControlReceipt {
                bot: f.bot.id,
                request,
            },
        )
    };
    assert_eq!(read_control(&f.db, &f.who).unwrap()["kind"], "access");
    f.db.prune_receipt_answers(messages::RETENTION_MS + 100)
        .unwrap();
    assert_eq!(read_control(&f.db, &f.who).unwrap()["kind"], "access");
    assert_eq!(
        change::apply(
            &mut f.db,
            &f.who,
            request,
            &action,
            messages::RETENTION_MS + 100
        )
        .err(),
        Some(Error::Expired)
    );
    let other = Person {
        owner: "other".into(),
        sender: f.who.sender.clone(),
    };
    assert_eq!(read_control(&f.db, &other).err(), Some(Error::NotAllowed));
}

#[test]
fn stale_policy_and_failed_write_leave_all_permission_fields_and_control_evidence_unchanged() {
    let mut f = Fixture::new();
    let request = Uuid::new_v4();
    let mut action = Change::Permissions {
        bot: f.bot.id,
        revision: 1,
        policy_revision: 2,
        access: koru_delegate_core::BotAccess::Workspace,
        selected_pages: vec![],
        connections: None,
        may_ask: Some(false),
    };
    assert_eq!(
        change::apply(&mut f.db, &f.who, request, &action, 2).err(),
        Some(Error::RevisionConflict)
    );
    if let Change::Permissions {
        policy_revision, ..
    } = &mut action
    {
        *policy_revision = 1;
    }
    f.db.connection.execute_batch("CREATE TRIGGER fail_access BEFORE UPDATE OF access ON bots BEGIN SELECT RAISE(ABORT,'injected'); END;").unwrap();
    assert_eq!(
        change::apply(&mut f.db, &f.who, request, &action, 2).err(),
        Some(Error::StorageUnavailable)
    );
    let bot = read::bot(&f.db.connection, &f.who, f.bot.id).unwrap();
    assert_eq!(bot.revision, 1);
    assert_eq!(bot.policy_revision, 1);
    assert!(bot.may_ask);
    assert!(bot.definition.access.access == koru_delegate_core::BotAccess::Default);
    assert_eq!(
        read::query(
            &f.db,
            &f.who,
            Query::ControlReceipt {
                bot: f.bot.id,
                request
            }
        )
        .err(),
        Some(Error::NotAllowed)
    );
}

#[test]
fn profile_scope_rechecks_person_home_and_placement_even_on_replay() {
    use koru_ai_core::bots::BotScope;
    let mut f = Fixture::new();
    let bot = f.bot.id;
    let workspace = f.bot.definition.access.workspace.as_uuid();
    let profile = Uuid::new_v4();
    let id = Uuid::new_v4();
    let proof = ProfileWorkspaces {
        workspace,
        profile,
        homes: vec![workspace],
    };
    let mut action = Change::SetScope {
        bot,
        workspace,
        profile,
        revision: f.bot.revision,
        scope: BotScope::Profile,
    };
    let person = Person {
        owner: f.who.owner.clone(),
        sender: format!("person:{}", f.who.owner),
    };
    let rev = f.db.assign_summary_rev();
    let call = |f: &mut Fixture, who: &Person, p: Option<&ProfileWorkspaces>, id, a: &Change| {
        change::apply_scoped(&mut f.db, who, id, a, 4, p)
    };
    assert_eq!(
        call(&mut f, &person, None, id, &action).err(),
        Some(Error::NotAllowed)
    );
    for (owner, sender) in [
        (person.owner.clone(), Uuid::new_v4().to_string()),
        ("other".to_string(), "person:other".to_string()),
    ] {
        assert_eq!(
            call(&mut f, &Person { owner, sender }, Some(&proof), id, &action).err(),
            Some(Error::NotAllowed)
        );
    }
    let wrong = ProfileWorkspaces {
        profile: Uuid::new_v4(),
        ..proof.clone()
    };
    let elsewhere = Uuid::new_v4();
    let bad = ProfileWorkspaces {
        workspace: elsewhere,
        profile,
        homes: vec![elsewhere],
    };
    let mut forged = action.clone();
    if let Change::SetScope { workspace, .. } = &mut forged {
        *workspace = elsewhere;
    }
    assert_eq!(
        call(&mut f, &person, Some(&bad), id, &forged).err(),
        Some(Error::NotAllowed)
    );
    assert_eq!(f.db.assign_summary_rev(), rev);
    let first = call(&mut f, &person, Some(&proof), id, &action).unwrap();
    assert!(!first.replayed);
    assert_eq!(f.db.assign_summary_rev(), rev + 1);
    assert!(
        call(&mut f, &person, Some(&proof), id, &action)
            .unwrap()
            .replayed
    );
    assert_eq!(
        call(&mut f, &person, Some(&wrong), id, &action).err(),
        Some(Error::NotAllowed)
    );
    assert_eq!(
        call(&mut f, &person, Some(&proof), Uuid::new_v4(), &action).err(),
        Some(Error::RevisionConflict)
    );
    if let Change::SetScope { scope, .. } = &mut action {
        *scope = BotScope::Workspace;
    }
    assert_eq!(
        call(&mut f, &person, Some(&proof), id, &action).err(),
        Some(Error::Conflict)
    );
    let now = read::bot(&f.db.connection, &person, bot).unwrap();
    assert_eq!(now.policy_revision, f.bot.policy_revision);
    assert_eq!(now.definition.access, f.bot.definition.access);
    assert_eq!(f.db.assign_summary_rev(), rev + 1);
    f.db.connection
        .execute("UPDATE bots SET lifecycle='archived'", [])
        .unwrap();
    assert_eq!(
        call(&mut f, &person, Some(&proof), id, &action).err(),
        Some(Error::NotAllowed)
    );
}
