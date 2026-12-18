// SPDX-License-Identifier: MPL-2.0
use super::*;
use koru_agent_wire::{AccountState, AgentWelcome};
#[test]
fn reply_must_match_the_request_and_the_account_must_still_be_active() {
    for (scope, generation, after, ok) in [
        (3, 7, 3, true),
        (2, 7, 3, false),
        (3, 9, 3, false),
        (3, 7, 4, false),
    ] {
        let mut input = frame::encode(
            FRAME_VERSION,
            &AgentGreeting::Welcome(Box::new(AgentWelcome {
                agent_version: "fixture".into(),
                protocol_version: PROTOCOL_VERSION,
                device_id: "device".into(),
                instance_id: "boot".into(),
                sync: Default::default(),
            })),
        )
        .unwrap();
        let status = |id, active_scope| FromAgent::Response {
            id,
            body: Response::Account {
                state: AccountState {
                    active_scope,
                    active_account_id: Some("account".into()),
                    stage: AccountStage::SignedIn,
                    ..Default::default()
                },
            },
        };
        for msg in [
            status(1, 3),
            FromAgent::Response {
                id: 2,
                body: Response::AccountQueued {
                    owner_scope: 3,
                    generation: 7,
                },
            },
            FromAgent::Push {
                body: Push::AccountResult {
                    owner_scope: scope,
                    generation,
                    result: AccountOperationResult::BotSession {
                        request: "request".into(),
                        peer: "peer".into(),
                    },
                },
            },
            status(3, after),
        ] {
            input.extend(frame::encode(FRAME_VERSION, &msg).unwrap());
        }
        let result = exchange(
            &input[..],
            Vec::new(),
            BotSessionIntent::Rejoin,
            false,
            "m1.fixture".into(),
            "a".repeat(64),
        );
        assert_eq!(result.is_ok(), ok);
    }
}
