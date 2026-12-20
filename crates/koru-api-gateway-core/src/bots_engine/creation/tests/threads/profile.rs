// SPDX-License-Identifier: MPL-2.0
use super::*;
use koru_ai_core::bots::{
    BotCommand, BotResponse, BotScope, ENGINE_CAPABILITIES, SCOPE_CAPABILITY, queue::*,
};
use koru_ai_wire::bot_routines::{Command as Queue, Response as Reply};
use serde_json::json;

struct Live {
    owner: BotOwner,
    placements: Mutex<BTreeMap<WorkspaceId, ProfileId>>,
}

impl BotAuthority for Live {
    fn owner(&self) -> Result<BotOwner, BotError> {
        Ok(self.owner)
    }
    fn workspace(&self, workspace: WorkspaceId) -> Result<ProfileId, BotError> {
        self.placements
            .lock()
            .unwrap()
            .get(&workspace)
            .copied()
            .ok_or(BotError::Forbidden)
    }
    fn page(&self, _: &BotPage) -> Result<(), BotError> {
        Err(BotError::Forbidden)
    }
    fn profile_workspaces(
        &self,
        owner: BotOwner,
        workspace: WorkspaceId,
    ) -> Result<(ProfileId, Vec<WorkspaceId>), BotError> {
        if owner != self.owner {
            return Err(BotError::Forbidden);
        }
        let placements = self.placements.lock().unwrap();
        let profile = *placements.get(&workspace).ok_or(BotError::Forbidden)?;
        let homes = placements
            .iter()
            .filter_map(|(&id, &p)| (profile == p).then_some(id))
            .collect();
        Ok((profile, homes))
    }
}

#[test]
fn profile_opt_in_uses_live_gateway_placements_only_and_rechecks_on_each_read() {
    let mut f = Fixture::new();
    let bot = creation(f.gateway.window_command(form(&f)).unwrap())
        .bot
        .unwrap();
    let home = f.store.home;
    let here = WorkspaceId::new();
    let other = WorkspaceId::new();
    let first = f.store.profile;
    let second = ProfileId::new();
    let store = Arc::new(Live {
        owner: f.store.owner,
        placements: Mutex::new(BTreeMap::from([
            (home, first),
            (here, first),
            (other, second),
        ])),
    });
    f.gateway.authority = store.clone();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let seen = requests.clone();
    let actual = f.gateway.call.clone();
    f.gateway.call = Arc::new(move |request| {
        seen.lock().unwrap().push(request.profile.clone());
        actual(request)
    });
    assert!(ENGINE_CAPABILITIES.contains(&SCOPE_CAPABILITY));
    let old = json!({"command":"list","workspace":home});
    let command: BotCommand = serde_json::from_value(old.clone()).unwrap();
    assert_eq!(serde_json::to_value(&command).unwrap(), old);
    let BotResponse::List { bots } = f.gateway.window_command(command).unwrap() else {
        panic!()
    };
    assert_eq!(bots.len(), 1);
    assert_eq!(bots[0].summary.as_ref().unwrap().scope, BotScope::Workspace);
    assert!(requests.lock().unwrap().pop().unwrap().is_none());

    let BotResponse::List { bots } = f
        .gateway
        .window_command(BotCommand::List {
            workspace: here,
            include_global: true,
        })
        .unwrap()
    else {
        panic!()
    };
    assert!(bots.is_empty());
    let proof = requests.lock().unwrap().pop().unwrap().unwrap();
    assert_eq!(proof.workspace, here.as_uuid());
    assert_eq!(proof.profile, first.as_uuid());
    assert_eq!(proof.homes.len(), 2);
    assert!(proof.homes.contains(&home.as_uuid()) && !proof.homes.contains(&other.as_uuid()));
    let waiting = Waiting {
        workspace: here,
        include_global: true,
        cursor: None,
        filter: None,
    };
    let call = |request| {
        f.gateway
            .routine_command(&principal(), Queue::Waiting(request))
    };
    let Reply::Waiting { page } = call(waiting).unwrap() else {
        panic!()
    };
    let tag = page.stamp.membership.unwrap();
    assert_eq!(
        call(Waiting {
            filter: Some(Filter::Bot(bot.id.as_uuid())),
            ..waiting
        })
        .err(),
        Some(Error::NotAllowed)
    );
    let room = C::WorkspaceRooms {
        workspace: here.as_uuid(),
        include_global: true,
        membership: None,
        after: None,
        limit: 5,
    };
    let R::WorkspaceRooms {
        items, membership, ..
    } = request(&f, room)
    else {
        panic!()
    };
    assert!(items.is_empty());
    assert_eq!(membership, Some(tag));

    store.placements.lock().unwrap().insert(here, second);
    let Reply::Waiting { page } = call(waiting).unwrap() else {
        panic!()
    };
    assert_ne!(page.stamp.membership, Some(tag));
    let proof = requests.lock().unwrap().pop().unwrap().unwrap();
    assert_eq!(proof.profile, second.as_uuid());
    assert!(proof.homes.contains(&other.as_uuid()) && !proof.homes.contains(&home.as_uuid()));
    let activity = BotCommand::ListActivity {
        workspace: here,
        include_global: true,
        cursor: Some(koru_ai_core::bots::BotActivityCursor {
            bot: None,
            thread: Uuid::new_v4(),
            membership: Some(tag),
        }),
    };
    assert_eq!(
        f.gateway.window_command(activity).err(),
        Some(Error::InvalidRequest)
    );
    store.placements.lock().unwrap().remove(&here);
    let len = requests.lock().unwrap().len();
    assert_eq!(call(waiting).err(), Some(Error::NotAllowed));
    assert_eq!(requests.lock().unwrap().len(), len);
}

#[test]
fn public_reads_refuse_injected_profile_workspaces_and_omit_default_options() {
    let workspace = WorkspaceId::new();
    let forged =
        json!({"workspace":workspace,"homes":[WorkspaceId::new()],"profile":ProfileId::new()});
    assert!(
        serde_json::from_value::<BotCommand>(
            json!({"command":"list","workspace":workspace,"include_global":true,"profile":forged})
        )
        .is_err()
    );
    let old = Queue::Waiting(Waiting {
        workspace,
        include_global: false,
        filter: None,
        cursor: None,
    });
    let mut wire = serde_json::to_value(old).unwrap();
    assert!(wire.get("include_global").is_none());
    wire["profile"] = forged.clone();
    assert!(serde_json::from_value::<Queue>(wire).is_err());
    let mut raw = serde_json::to_value(person::Command::Read {
        query: person::Query::WorkspaceRooms {
            workspace: workspace.as_uuid(),
            after: None,
            limit: 4,
        },
    })
    .unwrap();
    raw["profile"] = forged;
    assert!(serde_json::from_value::<person::Command>(raw).is_err());
}

#[test]
fn switch_global_and_back_changes_current_and_legacy_lists_only_where_eligible() {
    let mut f = Fixture::new();
    let bot = creation(f.gateway.window_command(form(&f)).unwrap())
        .bot
        .unwrap();
    let (home, here, other) = (f.store.home, WorkspaceId::new(), WorkspaceId::new());
    let (profile, foreign) = (f.store.profile, ProfileId::new());
    let store = Arc::new(Live {
        owner: f.store.owner,
        placements: Mutex::new(BTreeMap::from([
            (home, profile),
            (here, profile),
            (other, foreign),
        ])),
    });
    f.gateway.authority = store.clone();
    let roster = |workspace, include_global| {
        let BotResponse::List { bots } = f
            .gateway
            .window_command(BotCommand::List {
                workspace,
                include_global,
            })
            .unwrap()
        else {
            panic!()
        };
        bots
    };
    let set = |scope, expected_revision| BotCommand::SetScope {
        request_id: koru_ai_core::bots::BotRequestId::mint(),
        bot_id: bot.id,
        workspace: home,
        profile,
        expected_revision,
        scope,
    };
    let on = set(BotScope::Profile, bot.revision);
    let BotResponse::Bot { bot: wide } = f.gateway.window_command(on.clone()).unwrap() else {
        panic!()
    };
    assert_eq!(wide.summary.as_ref().unwrap().scope, BotScope::Profile);
    assert_eq!(wide.home_workspace, home);
    assert_eq!(wide.policy_revision, bot.policy_revision);
    assert_eq!(wide.revision, bot.revision + 1);
    assert_eq!(roster(home, false).len(), 1);
    assert_eq!(roster(home, true).len(), 1);
    assert!(roster(here, false).is_empty());
    assert!(roster(other, true).is_empty());
    assert_eq!(roster(here, true)[0].id, bot.id);
    store.placements.lock().unwrap().insert(home, foreign);
    assert_eq!(
        f.gateway.window_command(on.clone()).err(),
        Some(Error::NotAllowed)
    );
    assert!(roster(here, true).is_empty());
    store.placements.lock().unwrap().insert(home, profile);
    let off = set(BotScope::Workspace, wide.revision);
    let BotResponse::Bot { bot: local } = f.gateway.window_command(off).unwrap() else {
        panic!()
    };
    assert!(roster(here, true).is_empty());
    assert_eq!(local.summary.as_ref().unwrap().scope, BotScope::Workspace);
    let BotResponse::Bot { bot: replay } = f.gateway.window_command(on).unwrap() else {
        panic!()
    };
    assert_eq!(replay.revision, local.revision);
    assert_eq!(replay.summary.as_ref().unwrap().scope, BotScope::Workspace);
}
