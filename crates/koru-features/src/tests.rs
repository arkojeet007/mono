// SPDX-License-Identifier: MPL-2.0

use super::*;

#[test]
fn the_truthiness_rule_is_koru_envs() {
    for value in [
        None,
        Some(""),
        Some("0"),
        Some("false"),
        Some("No"),
        Some(" OFF "),
        Some("\toff\n"),
        Some("1"),
        Some("true"),
        Some("yes"),
        Some("On"),
        Some("anything"),
        Some(" 0 1 "),
    ] {
        assert_eq!(
            switch_value(value),
            koru_env::switch_value(value),
            "value {value:?}"
        );
    }
}

#[test]
fn a_set_variable_wins_in_both_directions_and_an_unset_one_keeps_the_baked_default() {
    let lookup = |pairs: &'static [(&'static str, &'static str)]| {
        move |name: &str| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.to_string())
        }
    };
    assert_eq!(
        Features::resolve(Features::ALL_OFF, lookup(&[])),
        Features::ALL_OFF,
        "nothing set, nothing baked: the simplified product"
    );
    assert_eq!(
        Features::resolve(Features::ALL_ON, lookup(&[])),
        Features::ALL_ON
    );
    let on = Features::resolve(
        Features::ALL_OFF,
        lookup(&[
            ("KORU_ENABLE_AI", "1"),
            ("KORU_ENABLE_TASKS", "yes"),
            ("KORU_ENABLE_CANVAS", "on"),
        ]),
    );
    assert_eq!(
        on,
        Features {
            ai: true,
            tasks: true,
            canvas: true,
            ..Features::ALL_OFF
        }
    );
    let off = Features::resolve(
        Features::ALL_ON,
        lookup(&[
            ("KORU_ENABLE_CLOUD_SYNC", "0"),
            ("KORU_ENABLE_REMINDERS", ""),
            ("KORU_ENABLE_SOCIALS", "off"),
        ]),
    );
    assert_eq!(
        off,
        Features {
            cloud_sync: false,
            reminders: false,
            socials: false,
            ..Features::ALL_ON
        }
    );
}

#[test]
fn agent_views_need_agents_and_are_off_by_default() {
    // Hidden again after the A2UI merge (maintainers, 2026-11-20).
    if option_env!("KORU_ENABLE_AGENT_VIEWS").is_none() {
        assert!(
            !Features::BAKED.agent_views,
            "the Agents and Artifacts views are hidden when unset"
        );
    }
    assert!(
        switch_value(Some("1")),
        "an explicit opt-in still shows them"
    );
    let tabs_only = Features {
        agents: true,
        ..Features::ALL_OFF
    };
    testing::with(tabs_only, || assert!(agents() && !agent_views()));
    let views_alone = Features {
        agent_views: true,
        ..Features::ALL_OFF
    };
    testing::with(views_alone, || {
        assert!(!agent_views(), "views of agents need agents on")
    });
    let both = Features {
        agents: true,
        agent_views: true,
        ..Features::ALL_OFF
    };
    testing::with(both, || assert!(agent_views()));
}

/// Starting Delegate follows the agent views: Koru AI alone shows chat and
/// the runs already made, not a way to start one.
#[test]
fn delegate_needs_ai_and_the_agent_views() {
    let ai_and_agents = Features {
        ai: true,
        agents: true,
        ..Features::ALL_OFF
    };
    testing::with(ai_and_agents, || {
        assert!(ai() && !delegate(), "the agent views are off")
    });
    testing::with(
        Features {
            agent_views: true,
            ..ai_and_agents
        },
        || assert!(delegate()),
    );
    testing::with(
        Features {
            ai: false,
            ..Features::ALL_ON
        },
        || assert!(agent_views() && !delegate(), "Koru AI is off"),
    );
    testing::with(
        Features {
            agents: false,
            ..Features::ALL_ON
        },
        || assert!(ai() && !delegate(), "agent views need agents"),
    );
}

/// **Bots follow agents alone, and a chat link is delivered when Koru AI or
/// Bots can open it** (QUESTIONS O32): every combination of the two
/// switches, with every other switch on and then off, so nothing else
/// leaks into either rule.
#[test]
fn bots_follow_agents_and_a_chat_link_needs_ai_or_bots() {
    for rest in [Features::ALL_ON, Features::ALL_OFF] {
        for ai_on in [false, true] {
            for agents_on in [false, true] {
                let features = Features {
                    ai: ai_on,
                    agents: agents_on,
                    ..rest
                };
                testing::with(features, || {
                    assert_eq!(bots(), agents_on, "{features}");
                    assert_eq!(chat_links(), ai_on || agents_on, "{features}");
                });
            }
        }
    }
}

#[test]
fn cloud_sync_ships_by_default_and_a_runtime_override_can_hide_it() {
    if option_env!("KORU_ENABLE_CLOUD_SYNC").is_none() {
        assert!(Features::BAKED.cloud_sync, "Cloud sync ships when unset");
    }

    let baked = Features {
        cloud_sync: true,
        ..Features::ALL_OFF
    };
    assert!(Features::resolve(baked, |_| None).cloud_sync);
    for off in ["", "0", "false", "no", "off"] {
        let resolved = Features::resolve(baked, |name| {
            (name == env::KORU_ENABLE_CLOUD_SYNC).then(|| off.to_owned())
        });
        assert!(!resolved.cloud_sync, "{off:?} hides Cloud sync");
    }
}

#[test]
fn an_unset_agents_flag_is_on_and_a_set_one_follows_the_rule() {
    assert!(switch_value_or(None, true), "unset: agents ship");
    assert!(!switch_value_or(None, false));
    for off in ["", "0", "false", "no", " OFF "] {
        assert!(
            !switch_value_or(Some(off), true),
            "{off:?} turns agents off"
        );
    }
    for on in ["1", "true", "yes", "on"] {
        assert!(switch_value_or(Some(on), false), "{on:?}");
    }
}

#[test]
fn the_names_are_the_ones_the_registry_declares() {
    for name in env::ALL {
        let var = koru_env::get(name).unwrap_or_else(|| panic!("{name} is not in koru-env VARS"));
        assert_eq!(var.kind, koru_env::Kind::Switch, "{name}");
    }
}

#[test]
fn a_test_build_shows_everything_and_an_override_is_per_thread() {
    assert_eq!(*features(), Features::ALL_ON);
    testing::with(Features::ALL_OFF, || {
        assert!(
            !ai()
                && !tasks()
                && !agents()
                && !code()
                && !reminders()
                && !cloud_sync()
                && !canvas()
                && !socials()
                && !mini_apps()
        );
        // Nested overrides restore the outer one.
        testing::with(
            Features {
                tasks: true,
                ..Features::ALL_OFF
            },
            || assert!(tasks() && !ai()),
        );
        assert!(!tasks());
        let other = std::thread::spawn(features).join().expect("thread");
        assert_eq!(*other, Features::ALL_ON, "another thread is not overridden");
    });
    assert_eq!(*features(), Features::ALL_ON);
}

#[test]
fn mini_apps_are_off_by_default_and_overridable_in_both_directions() {
    if option_env!("KORU_ENABLE_MINI_APPS").is_none() {
        assert!(
            !Features::BAKED.mini_apps,
            "mini-apps are hidden when unset"
        );
    }
    let enabled = Features::resolve(Features::ALL_OFF, |name| {
        (name == env::KORU_ENABLE_MINI_APPS).then(|| "1".to_owned())
    });
    assert!(enabled.mini_apps);
    let disabled = Features::resolve(Features::ALL_ON, |name| {
        (name == env::KORU_ENABLE_MINI_APPS).then(|| "0".to_owned())
    });
    assert!(!disabled.mini_apps);
    testing::with(disabled, || assert!(!mini_apps()));
}

#[test]
fn projects_ship_in_every_channel_and_one_switch_turns_them_off() {
    // No channel decides any more: the default for an unset switch is on,
    // exactly as for agents, Tasks and Koru AI, and a set value still wins.
    assert!(switch_value_or(None, true), "unset: Projects ship");
    for off in ["0", "false", "no", "off", ""] {
        assert!(
            !switch_value_or(Some(off), true),
            "KORU_ENABLE_CODE={off:?} hides Projects"
        );
    }
    if option_env!("KORU_ENABLE_CODE").is_none() {
        assert!(ENABLE_CODE, "Projects ship when the switch is unset");
    }
    // Needs agents on as well.
    let code_alone = Features {
        code: true,
        ..Features::ALL_OFF
    };
    testing::with(code_alone, || assert!(!code(), "Code needs agents on"));
    let agents_alone = Features {
        agents: true,
        ..Features::ALL_OFF
    };
    testing::with(agents_alone, || {
        assert!(
            agents() && !code(),
            "agents alone keeps Projects hidden (KORU_ENABLE_CODE=0)"
        )
    });
    let both = Features {
        agents: true,
        code: true,
        ..Features::ALL_OFF
    };
    testing::with(both, || assert!(code()));

    // Runtime override works in both directions.
    let baked_off = Features {
        agents: true,
        code: false,
        ..Features::ALL_OFF
    };
    assert!(
        Features::resolve(baked_off, |n| {
            (n == env::KORU_ENABLE_CODE).then(|| "1".to_owned())
        })
        .code
    );
    let baked_on = Features {
        agents: true,
        code: true,
        ..Features::ALL_OFF
    };
    assert!(
        !Features::resolve(baked_on, |n| {
            (n == env::KORU_ENABLE_CODE).then(|| "0".to_owned())
        })
        .code
    );
}

#[test]
fn the_summary_names_every_flag() {
    assert_eq!(
        Features::ALL_OFF.to_string(),
        "cloud_sync=off agents=off agent_views=off code=off tasks=off ai=off reminders=off canvas=off socials=off mini_apps=off"
    );
}
