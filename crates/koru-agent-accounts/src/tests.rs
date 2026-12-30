// SPDX-License-Identifier: MPL-2.0

use super::*;

fn accounts() -> (tempfile::TempDir, Accounts) {
    let dir = tempfile::tempdir().unwrap();
    let person = dir.path().join("person");
    std::fs::create_dir_all(person.join(CLAUDE).join("skills")).unwrap();
    std::fs::write(
        person.join(CLAUDE).join("settings.json"),
        br#"{"apiKeyHelper":"x","theme":"dark"}"#,
    )
    .unwrap();
    std::fs::write(person.join(CLAUDE).join("CLAUDE.md"), b"mine").unwrap();
    std::fs::create_dir_all(person.join(CODEX)).unwrap();
    std::fs::write(
        person.join(CODEX).join("config.toml"),
        b"model = \"m\"
",
    )
    .unwrap();
    let accounts = Accounts::in_root(&dir.path().join("root")).with_person_homes(person);
    (dir, accounts)
}

/// **A new home is set up from the person's own** (D2): their skills linked,
/// their settings copied without what would outrank the login, Codex's
/// login kept in a file; and removing the account leaves their folders.
#[test]
fn a_new_home_links_and_copies_the_persons_setup() {
    let (dir, accounts) = accounts();
    let claude = accounts.add(CLAUDE).unwrap();
    let home = accounts.home(CLAUDE, &claude.id);
    assert!(home.join("skills").is_dir(), "linked");
    assert_eq!(std::fs::read(home.join("CLAUDE.md")).unwrap(), b"mine");
    let settings: serde_json::Value =
        serde_json::from_slice(&std::fs::read(home.join("settings.json")).unwrap()).unwrap();
    assert_eq!(settings, serde_json::json!({ "theme": "dark" }));
    let codex = accounts.add(CODEX).unwrap();
    let config =
        std::fs::read_to_string(accounts.home(CODEX, &codex.id).join("config.toml")).unwrap();
    assert!(config.starts_with("cli_auth_credentials_store = \"file\""));
    accounts.remove(&claude.id).unwrap();
    assert!(!home.exists());
    assert!(
        dir.path()
            .join("person")
            .join(CLAUDE)
            .join("skills")
            .is_dir(),
        "theirs untouched"
    );
}

fn ready(accounts: &Accounts, kind: &str) -> Account {
    let account = accounts.add(kind).unwrap();
    let id = account.id.clone();
    accounts
        .update(|registry| {
            let row = registry.account_mut(&id).unwrap();
            row.state = State::Ready;
            row.identity.email = Some(format!("{id}@example.com"));
        })
        .unwrap();
    accounts.read().account(&id).unwrap().clone()
}

#[test]
fn no_registry_is_system_default_for_every_agent() {
    let (_dir, accounts) = accounts();
    assert_eq!(accounts.read(), Registry::default());
    for kind in KINDS {
        assert_eq!(accounts.launch_env(kind), Ok(None));
    }
    assert_eq!(accounts.launch_env("opencode"), Ok(None));
}

#[test]
fn a_new_account_is_signing_in_and_not_launchable() {
    let (_dir, accounts) = accounts();
    let account = accounts.add(CLAUDE).unwrap();
    assert_eq!(account.state, State::SigningIn);
    let home = accounts.home(CLAUDE, &account.id);
    assert!(home.is_dir());
    assert!(home.parent().unwrap().join("owner.json").is_file());
    assert!(
        !accounts.set_active(CLAUDE, Some(&account.id)).unwrap(),
        "only a ready account can be made active"
    );
    assert_eq!(accounts.launch_env(CLAUDE), Ok(None));
}

#[test]
fn the_active_account_is_what_a_launch_runs_on() {
    let (_dir, accounts) = accounts();
    let account = ready(&accounts, CLAUDE);
    assert!(accounts.set_active(CLAUDE, Some(&account.id)).unwrap());
    let registry = accounts.read();
    assert_eq!(registry.generation, 1);
    let env = accounts.launch_env(CLAUDE).unwrap().unwrap();
    assert_eq!(env.account, account.id);
    assert_eq!(
        env.set,
        vec![(
            "CLAUDE_CONFIG_DIR".into(),
            accounts.home(CLAUDE, &account.id).into_os_string()
        )]
    );
    assert!(env.unset.contains(&"ANTHROPIC_API_KEY".into()));
    // Codex is untouched by Claude's account.
    assert_eq!(accounts.launch_env(CODEX), Ok(None));
    // Back to System default.
    assert!(accounts.set_active(CLAUDE, None).unwrap());
    assert_eq!(accounts.launch_env(CLAUDE), Ok(None));
    assert_eq!(accounts.read().generation, 2);
}

#[test]
fn an_active_account_that_needs_sign_in_refuses_rather_than_falls_back() {
    let (_dir, accounts) = accounts();
    let account = ready(&accounts, CODEX);
    accounts.set_active(CODEX, Some(&account.id)).unwrap();
    accounts
        .update(|registry| registry.account_mut(&account.id).unwrap().state = State::NeedsSignIn)
        .unwrap();
    assert_eq!(accounts.launch_env(CODEX), Err(LaunchRefusal::NeedsSignIn));
}

#[test]
fn removing_an_account_deletes_its_folder_and_returns_to_system_default() {
    let (_dir, accounts) = accounts();
    let account = ready(&accounts, CLAUDE);
    accounts.set_active(CLAUDE, Some(&account.id)).unwrap();
    let folder = accounts
        .home(CLAUDE, &account.id)
        .parent()
        .unwrap()
        .to_path_buf();
    accounts.remove(&account.id).unwrap();
    assert!(!folder.exists());
    let registry = accounts.read();
    assert!(registry.account(&account.id).is_none());
    assert!(registry.active.get(CLAUDE).is_none());
    assert_eq!(accounts.launch_env(CLAUDE), Ok(None));
}

#[test]
fn a_folder_not_provably_the_accounts_is_left_alone() {
    let (_dir, accounts) = accounts();
    let account = ready(&accounts, CLAUDE);
    let folder = accounts
        .home(CLAUDE, &account.id)
        .parent()
        .unwrap()
        .to_path_buf();
    std::fs::write(folder.join("owner.json"), br#"{"id":"someone-else"}"#).unwrap();
    accounts.remove(&account.id).unwrap();
    assert!(folder.exists(), "not deleted");
    assert!(accounts.read().account(&account.id).is_none());
}

#[test]
fn a_newer_registry_is_read_as_empty_and_never_written() {
    let (_dir, accounts) = accounts();
    std::fs::create_dir_all(accounts.registry_path().parent().unwrap()).unwrap();
    std::fs::write(
        accounts.registry_path(),
        br#"{"format":2,"generation":9,"active":{"claude":"x"},"accounts":[]}"#,
    )
    .unwrap();
    assert_eq!(accounts.read(), Registry::default());
    assert!(accounts.set_active(CLAUDE, None).is_err());
}

#[test]
fn claude_status_is_an_identity_only_for_a_subscription_login() {
    let status = serde_json::json!({
        "loggedIn": true, "authMethod": "claude.ai", "email": "ada@example.com",
        "orgName": "Ada's Organization", "subscriptionType": "max",
    });
    let identity = claude_identity(&status).unwrap();
    assert_eq!(identity.email.as_deref(), Some("ada@example.com"));
    assert_eq!(identity.plan.as_deref(), Some("max"));
    assert!(claude_identity(&serde_json::json!({ "loggedIn": false })).is_none());
    assert!(
        claude_identity(&serde_json::json!({ "loggedIn": true, "authMethod": "api_key" }))
            .is_none()
    );
}

#[test]
fn codex_auth_names_the_chatgpt_login() {
    use base64::Engine as _;
    let claims = serde_json::json!({
        "email": "ada@example.com",
        "https://api.openai.com/auth": { "chatgpt_plan_type": "pro" },
    });
    let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .encode(serde_json::to_vec(&claims).unwrap());
    let auth = serde_json::json!({ "tokens": { "id_token": format!("h.{payload}.s") } });
    let identity = codex_identity(&auth).unwrap();
    assert_eq!(identity.email.as_deref(), Some("ada@example.com"));
    assert_eq!(identity.plan.as_deref(), Some("pro"));
    assert!(codex_identity(&serde_json::json!({ "OPENAI_API_KEY": "k" })).is_none());
}

#[test]
fn copied_settings_drop_what_would_outrank_the_login() {
    let mut settings = serde_json::json!({
        "apiKeyHelper": "x",
        "env": { "ANTHROPIC_API_KEY": "k", "KEEP": "1" },
        "theme": "dark",
    });
    home::sanitize_claude_settings(&mut settings);
    assert_eq!(
        settings,
        serde_json::json!({ "env": { "KEEP": "1" }, "theme": "dark" })
    );
}

#[test]
fn codex_config_keeps_its_login_in_a_file() {
    let config = "model = \"gpt-5\"\ncli_auth_credentials_store = \"keyring\"\n[profiles.x]\nmodel = \"y\"\n";
    let out = home::codex_config_with_file_store(config);
    assert!(out.starts_with("cli_auth_credentials_store = \"file\"\n"));
    assert_eq!(out.matches("cli_auth_credentials_store").count(), 1);
    assert!(out.contains("[profiles.x]"));
}

/// **A chat keeps the account it started on** (2026-11-30): it is held on
/// the default when it starts; the default moving later does not move it;
/// switching the chat moves only that chat; a removed account sends its
/// chats back to the default.
#[test]
fn a_chat_keeps_its_account_when_the_default_moves() {
    let (_dir, accounts) = accounts();
    let a = ready(&accounts, CLAUDE);
    let b = ready(&accounts, CLAUDE);
    accounts.set_active(CLAUDE, Some(&a.id)).unwrap();
    let chat = Holder::Chat("c1");
    assert_eq!(accounts.hold(CLAUDE, chat).unwrap(), Some(a.id.clone()));
    accounts.set_active(CLAUDE, Some(&b.id)).unwrap();
    let on = |holder| {
        accounts
            .launch_env_for(CLAUDE, holder)
            .unwrap()
            .map(|env| env.account)
    };
    assert_eq!(on(Some(chat)), Some(a.id.clone()), "the chat stays on A");
    assert_eq!(
        on(Some(Holder::Chat("c2"))),
        Some(b.id.clone()),
        "a new chat starts on B"
    );
    assert_eq!(on(None), Some(b.id.clone()));
    // Holding again does not move it.
    assert_eq!(accounts.hold(CLAUDE, chat).unwrap(), Some(a.id.clone()));

    // The person switches the chat: only it moves; the own login is a choice too.
    assert!(accounts.pin(CLAUDE, chat, None).unwrap());
    assert_eq!(on(Some(chat)), None);
    assert!(accounts.pin(CLAUDE, chat, Some(&b.id)).unwrap());
    assert_eq!(on(Some(chat)), Some(b.id.clone()));
    // A Bot keeps its own the same way, apart from chats.
    let bot = Holder::Bot("b1");
    assert!(accounts.pin(CLAUDE, bot, Some(&a.id)).unwrap());
    assert_eq!(on(Some(bot)), Some(a.id.clone()));

    // Removing A sends the Bot back to the default.
    accounts.remove(&a.id).unwrap();
    assert_eq!(on(Some(bot)), Some(b.id.clone()));
    assert!(!accounts.read().pinned(CLAUDE, bot));
}

/// An account that is not signed in cannot be chosen for a chat.
#[test]
fn only_a_ready_account_can_be_chosen_for_a_chat() {
    let (_dir, accounts) = accounts();
    let pending = accounts.add(CLAUDE).unwrap();
    assert!(
        !accounts
            .pin(CLAUDE, Holder::Chat("c"), Some(&pending.id))
            .unwrap()
    );
    let codex = ready(&accounts, CODEX);
    assert!(
        !accounts
            .pin(CLAUDE, Holder::Chat("c"), Some(&codex.id))
            .unwrap()
    );
}

/// **A name the person gives** stands in for the email; an empty one goes
/// back to it.
#[test]
fn an_account_is_named_by_the_person_else_by_its_email() {
    let (_dir, accounts) = accounts();
    let account = ready(&accounts, CLAUDE);
    let name = |accounts: &Accounts| accounts.read().account(&account.id).unwrap().display_name();
    assert_eq!(name(&accounts), Some(format!("{}@example.com", account.id)));
    assert!(accounts.rename(&account.id, " Work ").unwrap());
    assert_eq!(name(&accounts).as_deref(), Some("Work"));
    assert!(accounts.rename(&account.id, "").unwrap());
    assert_eq!(name(&accounts), Some(format!("{}@example.com", account.id)));
}

/// The sign-in page is the first address the agent prints.
#[test]
fn the_sign_in_address_is_read_from_the_agents_output() {
    assert_eq!(
        sign_in_url("  https://auth.openai.com/oauth/authorize?x=1&y=2 ").as_deref(),
        Some("https://auth.openai.com/oauth/authorize?x=1&y=2")
    );
    assert_eq!(
        sign_in_url("Open \x1b[4mhttps://cursor.com/api/auth/login?id=1\x1b[0m).").as_deref(),
        Some("https://cursor.com/api/auth/login?id=1")
    );
    assert_eq!(
        sign_in_url("Starting local login server on http://localhost:1455."),
        None
    );
}

/// **A new account wears a colour** its agent's others do not, and the
/// person can change it to another workspace colour, never to a name the
/// palette does not have.
#[test]
fn a_new_account_wears_a_colour_of_its_own() {
    let (_dir, accounts) = accounts();
    let a = accounts.add(CLAUDE).unwrap();
    let b = accounts.add(CLAUDE).unwrap();
    let (ca, cb) = (a.color.clone().unwrap(), b.color.clone().unwrap());
    assert!(COLOR_NAMES.contains(&ca.as_str()));
    assert_ne!(ca, cb, "a colour the other does not wear");
    let other = COLOR_NAMES.iter().find(|name| **name != ca).unwrap();
    assert!(accounts.set_color(&a.id, other).unwrap());
    assert!(!accounts.set_color(&a.id, "#ff0000").unwrap());
    assert_eq!(
        accounts.read().account(&a.id).unwrap().color.as_deref(),
        Some(*other)
    );
}

/// **The own login can be removed from Koru** (2026-11-30) once another
/// account is the default: chats on it move to the default, it cannot be
/// chosen again until it is shown; removing the last account brings it back.
#[test]
fn the_own_login_can_be_removed_once_another_is_the_default() {
    let (_dir, accounts) = accounts();
    let a = ready(&accounts, CLAUDE);
    let chat = Holder::Chat("c");
    accounts.hold(CLAUDE, chat).unwrap();
    assert!(
        !accounts.hide_own(CLAUDE).unwrap(),
        "not while it is the default"
    );
    accounts.set_active(CLAUDE, Some(&a.id)).unwrap();
    assert!(accounts.hide_own(CLAUDE).unwrap());
    assert!(accounts.read().own_hidden(CLAUDE));
    assert_eq!(
        accounts.read().chosen(CLAUDE, Some(chat)),
        Some(a.id.as_str()),
        "moved"
    );
    assert!(!accounts.set_active(CLAUDE, None).unwrap());
    assert!(!accounts.pin(CLAUDE, chat, None).unwrap());
    accounts.remove(&a.id).unwrap();
    assert!(
        !accounts.read().own_hidden(CLAUDE),
        "back with no account left"
    );
    let b = ready(&accounts, CLAUDE);
    accounts.set_active(CLAUDE, Some(&b.id)).unwrap();
    assert!(accounts.hide_own(CLAUDE).unwrap());
    assert!(accounts.show_own(CLAUDE).unwrap());
    assert!(accounts.set_active(CLAUDE, None).unwrap());
}

#[test]
fn claude_cleared_credentials_are_detected_and_refuse_launch_with_needs_sign_in() {
    let (_dir, accounts) = accounts();
    let account = ready(&accounts, CLAUDE);
    accounts.set_active(CLAUDE, Some(&account.id)).unwrap();
    let home = accounts.home(CLAUDE, &account.id);

    // No .credentials.json (e.g. macOS Keychain): conservative false.
    assert!(!credentials_need_sign_in(CLAUDE, &home));

    // Expired access token with valid refresh token: still refreshable by CLI.
    fs::write(
        home.join(".credentials.json"),
        serde_json::json!({
            "claudeAiOauth": {
                "accessToken": "expired-token",
                "refreshToken": "valid-refresh",
                "expiresAt": 0,
                "refreshTokenExpiresAt": now_ms() + 60_000,
            }
        })
        .to_string(),
    )
    .unwrap();
    assert!(!credentials_need_sign_in(CLAUDE, &home));

    // Cleared access & refresh tokens: definitively needs sign-in.
    fs::write(
        home.join(".credentials.json"),
        serde_json::json!({
            "claudeAiOauth": {
                "accessToken": "",
                "refreshToken": "",
                "expiresAt": 0,
            }
        })
        .to_string(),
    )
    .unwrap();
    assert!(credentials_need_sign_in(CLAUDE, &home));
    assert_eq!(
        accounts.launch_env_for(CLAUDE, None),
        Err(LaunchRefusal::NeedsSignIn)
    );
    assert_eq!(
        accounts.read().account(&account.id).unwrap().state,
        State::NeedsSignIn
    );
}

#[test]
fn probe_candidates_prefer_active_ready_managed_account() {
    let (_dir, accounts) = accounts();
    let first = ready(&accounts, CLAUDE);
    let second = ready(&accounts, CLAUDE);
    assert!(accounts.set_active(CLAUDE, Some(&second.id)).unwrap());

    let candidates = accounts.probe_candidates(CLAUDE);
    let ids: Vec<Option<&str>> = candidates
        .iter()
        .map(|env| env.as_ref().map(|env| env.account.as_str()))
        .collect();
    assert_eq!(
        ids,
        vec![Some(second.id.as_str()), Some(first.id.as_str())],
        "active managed account comes first, with another ready account as fallback"
    );
    // Unsupported agents always probe System default.
    assert_eq!(accounts.probe_candidates("opencode"), vec![None]);
}

#[test]
fn probe_candidates_skip_hidden_or_expired_system_default_when_managed_account_ready() {
    let (dir, accounts) = accounts();
    let account = ready(&accounts, CLAUDE);

    // System default active and present: try System default first, then ready managed account.
    let ids: Vec<Option<String>> = accounts
        .probe_candidates(CLAUDE)
        .into_iter()
        .map(|env| env.map(|env| env.account))
        .collect();
    assert_eq!(ids, vec![None, Some(account.id.clone())]);

    // When System default is hidden (even if no active id is set), probe the ready managed account directly.
    accounts
        .update(|registry| {
            registry.hidden.insert(CLAUDE.to_owned());
        })
        .unwrap();
    let ids: Vec<Option<String>> = accounts
        .probe_candidates(CLAUDE)
        .into_iter()
        .map(|env| env.map(|env| env.account))
        .collect();
    assert_eq!(ids, vec![Some(account.id.clone())]);

    // When System default is visible again but has expired credentials, skip straight to managed.
    assert!(accounts.show_own(CLAUDE).unwrap());
    fs::write(
        dir.path()
            .join("person")
            .join(CLAUDE)
            .join(".credentials.json"),
        serde_json::json!({
            "claudeAiOauth": {
                "accessToken": "",
                "refreshToken": "",
                "expiresAt": 0,
            }
        })
        .to_string(),
    )
    .unwrap();
    let ids: Vec<Option<String>> = accounts
        .probe_candidates(CLAUDE)
        .into_iter()
        .map(|env| env.map(|env| env.account))
        .collect();
    assert_eq!(ids, vec![Some(account.id.clone())]);
}

#[test]
fn probe_candidates_fall_back_when_active_managed_account_needs_sign_in() {
    let (_dir, accounts) = accounts();
    let first = ready(&accounts, CLAUDE);
    let second = ready(&accounts, CLAUDE);
    assert!(accounts.set_active(CLAUDE, Some(&first.id)).unwrap());
    assert!(accounts.mark_needs_sign_in(&first.id).unwrap());

    let ids: Vec<Option<String>> = accounts
        .probe_candidates(CLAUDE)
        .into_iter()
        .map(|env| env.map(|env| env.account))
        .collect();
    assert_eq!(ids, vec![Some(second.id), None]);
}

#[test]
fn launch_env_for_home_resolves_managed_system_default_custom_and_refusals() {
    let (dir, accounts) = accounts();
    let first = ready(&accounts, CLAUDE);
    let second = ready(&accounts, CLAUDE);
    assert!(accounts.set_active(CLAUDE, Some(&second.id)).unwrap());

    // Update the person's CLAUDE.md so we verify D2 copy refresh on pinned resume.
    let person_claude = dir.path().join("person").join(CLAUDE);
    std::fs::write(person_claude.join("CLAUDE.md"), b"updated").unwrap();

    // 1. Pinned to managed account `first` while `second` is active.
    let first_home = accounts.home(CLAUDE, &first.id);
    let managed = accounts
        .launch_env_for_home(CLAUDE, &first_home)
        .unwrap()
        .unwrap();
    match managed {
        HomeLaunchEnv::Managed(env) => {
            assert_eq!(env.account, first.id);
            assert_eq!(
                env.set,
                vec![(
                    "CLAUDE_CONFIG_DIR".into(),
                    first_home.clone().into_os_string()
                )]
            );
            assert!(env.unset.contains(&"ANTHROPIC_API_KEY".into()));
        }
        other => panic!("expected Managed, got {other:?}"),
    }
    assert_eq!(
        std::fs::read(first_home.join("CLAUDE.md")).unwrap(),
        b"updated",
        "D2 copies refreshed for pinned managed account"
    );

    // 2. Pinned to System default while managed account `second` is active:
    //    must unset CLAUDE_CONFIG_DIR rather than setting it explicitly (D1).
    assert_eq!(
        accounts.launch_env_for_home(CLAUDE, &person_claude),
        Ok(Some(HomeLaunchEnv::SystemDefault {
            unset_home: "CLAUDE_CONFIG_DIR".into(),
        }))
    );

    // 3. Pinned to an explicit custom directory outside accounts_dir.
    let custom_dir = dir.path().join("custom-claude");
    std::fs::create_dir_all(&custom_dir).unwrap();
    assert_eq!(
        accounts.launch_env_for_home(CLAUDE, &custom_dir),
        Ok(Some(HomeLaunchEnv::CustomHome {
            var: "CLAUDE_CONFIG_DIR".into(),
            path: custom_dir.clone(),
        }))
    );

    // 4. Pinned to a managed account needing sign-in refuses (never falls back to `second`).
    assert!(accounts.mark_needs_sign_in(&first.id).unwrap());
    assert_eq!(
        accounts.launch_env_for_home(CLAUDE, &first_home),
        Err(LaunchRefusal::NeedsSignIn)
    );

    // 5. Pinned to a removed managed account's folder refuses as Unavailable.
    accounts.remove(&first.id).unwrap();
    assert_eq!(
        accounts.launch_env_for_home(CLAUDE, &first_home),
        Err(LaunchRefusal::Unavailable)
    );

    // 6. Codex works symmetrically; unsupported agents return Ok(None).
    let codex_acc = ready(&accounts, CODEX);
    assert!(accounts.set_active(CODEX, Some(&codex_acc.id)).unwrap());
    assert_eq!(
        accounts.launch_env_for_home(CODEX, &dir.path().join("person").join(CODEX)),
        Ok(Some(HomeLaunchEnv::SystemDefault {
            unset_home: "CODEX_HOME".into(),
        }))
    );
    assert_eq!(
        accounts.launch_env_for_home("opencode", &custom_dir),
        Ok(None)
    );
}
