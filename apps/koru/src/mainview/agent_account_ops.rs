// SPDX-License-Identifier: MPL-2.0

//! **Agent accounts in this window** (docs/features/agent-accounts): each
//! agent's accounts inside its row on *Settings → Coding → Agent runtimes*
//! (the user's design *5 · Settings, Agent runtimes*, 2026-11-30), the
//! account strip at the foot of each chat's model popover (*4 · A3 in A2's
//! place*), and what their buttons do.
//!
//! **The Settings account is the default; a chat keeps its own**
//! (2026-11-30: "If a session starts with account A and I switch settings
//! to use B don't switch them all. Let the user switch if they want to
//! only."). *Use* in Settings changes what new chats, Bots and terminal
//! tabs start on; the strip in a chat's popover switches that chat alone.
//!
//! **Signing in happens in the browser** (`crate::agent_accounts`): the
//! row reads *Signing in… finish in your browser*, with *Open sign-in page*
//! and *Cancel*, until the agent's sign-in ends and the account is checked.

use koru_i18n::{Key, fill, t};
use koru_settings_ui::{AgentAccountLimit, AgentAccountRow, AgentAccounts};

use super::MainView;
use super::tab::TabView;
use crate::agent_accounts::{self, State, Usage, Who};

impl MainView {
    /// **Each agent's accounts**, for the Settings page: one per agent
    /// accounts are offered for and that is switched on, the person's own
    /// login first, the default one in use with its limits.
    pub(super) fn agent_account_cards(&self) -> Vec<AgentAccounts> {
        if !agent_accounts::available() {
            return Vec::new();
        }
        let lang = crate::format::lang();
        let registry = agent_accounts::registry();
        self.agent_provider_rows()
            .into_iter()
            .filter(|row| row.on && agent_accounts::supported(&row.key))
            .map(|row| {
                let active = registry.active.get(&row.key).cloned();
                let own_label = registry
                    .default_name(&row.key)
                    .map(str::to_owned)
                    .unwrap_or_else(|| t(lang, Key::AgentAccountSystemDefault).to_owned());
                let own_color = registry.default_color(&row.key).map(str::to_owned);
                let own: Who = (row.key.clone(), None);
                let mut rows = vec![AgentAccountRow {
                    id: None,
                    letter: agent_accounts::tile_letter(&own_label),
                    color: own_color,
                    label: own_label.clone(),
                    detail: detail(
                        active.is_none(),
                        &fill(t(lang, Key::AgentAccountSystemDefaultHint), &[&row.name]),
                        &own,
                    ),
                    active: active.is_none(),
                    usable: true,
                    needs_sign_in: false,
                    signing_in: false,
                    sign_in_page: false,
                    limits: limits(&own),
                }];
                let mut in_use = active.is_none().then(|| (own_label, own.clone()));
                for account in registry.of_kind(&row.key) {
                    if account.state == State::Removing {
                        continue;
                    }
                    let is_active = active.as_deref() == Some(account.id.as_str());
                    let who: Who = (row.key.clone(), Some(account.id.clone()));
                    let label = agent_accounts::account_label(account);
                    let signing_in = agent_accounts::signing_in(&account.id);
                    let mut what = Vec::new();
                    // A named account says its email under its name.
                    if account.name.is_some()
                        && let Some(email) = account.identity.email.as_deref()
                    {
                        what.push(email.to_owned());
                    }
                    if let Some(plan) = account.identity.plan.as_deref() {
                        what.push(agent_accounts::plan_label(plan));
                    }
                    let state = if agent_accounts::checking(&account.id) {
                        Some(t(lang, Key::AgentAccountChecking).to_owned())
                    } else if signing_in || account.state == State::SigningIn {
                        Some(t(lang, Key::AgentAccountSigningIn).to_owned())
                    } else if account.state == State::NeedsSignIn {
                        Some(t(lang, Key::AgentAccountNeedsSignIn).to_owned())
                    } else {
                        None
                    };
                    if is_active {
                        in_use = Some((label.clone(), who.clone()));
                    }
                    rows.push(AgentAccountRow {
                        id: Some(account.id.clone()),
                        letter: agent_accounts::initials(account),
                        color: Some(agent_accounts::color_name(account)),
                        label,
                        detail: match state {
                            Some(state) => state,
                            None => detail(is_active, &what.join(" \u{b7} "), &who),
                        },
                        active: is_active,
                        usable: account.state == State::Ready,
                        needs_sign_in: account.state != State::Ready && !signing_in,
                        signing_in,
                        sign_in_page: signing_in
                            && agent_accounts::sign_in_url(&account.id).is_some(),
                        limits: if is_active { limits(&who) } else { Vec::new() },
                    });
                }
                let default_hidden = registry.own_hidden(&row.key);
                if default_hidden {
                    rows.retain(|row| row.id.is_some());
                }
                let status = in_use.map(|(label, who)| status_words(&label, &who));
                AgentAccounts {
                    key: row.key,
                    name: row.name,
                    rows,
                    status,
                    default_hidden,
                }
            })
            .collect()
    }

    /// Hand every Settings tab the accounts. Answers whether one moved.
    pub(super) fn sync_agent_accounts(&mut self) -> bool {
        let cards = self.agent_account_cards();
        self.each_tab_mut(|tab| match &mut tab.view {
            TabView::Settings(view) => view.set_agent_accounts(cards.clone()),
            _ => false,
        })
    }

    /// **The accounts moved** — a reading landed, a sign-in was checked, an
    /// account was added, switched, renamed or removed, here or in another
    /// window: the page and the popovers read again. Called on every
    /// maintenance pass; costs a comparison when nothing moved.
    pub(super) fn maintain_agent_accounts(&mut self) -> bool {
        if agent_accounts::available() {
            // Pick up live rate-limit updates written by `koru-session-host`
            // or `koru-bot` workers (one `fs::metadata` stat when unchanged).
            agent_accounts::sync_cached_usage();
            // Poll usage only when Settings is actually showing the Agent
            // providers page — active account per agent, plus every account of
            // an agent whose accounts drawer is explicitly expanded.
            for (_, group) in self.panes.iter_groups() {
                if let TabView::Settings(settings) = &group.tabs().active_tab().view
                    && settings.page() == koru_settings_ui::PageId::AgentProviders
                {
                    let expanded = settings.open_agent_accounts_kind();
                    for kind in koru_agent_accounts::KINDS {
                        if expanded == Some(kind) {
                            agent_accounts::want_kind_usage(kind, false);
                        } else {
                            agent_accounts::want_active_usage(kind, false);
                        }
                    }
                }
            }
        }
        let seen = Some((
            agent_accounts::generation(),
            agent_accounts::registry_stamp(),
        ));
        if seen == self.accounts_generation {
            return false;
        }
        self.accounts_generation = seen;
        if let Some(failure) = agent_accounts::take_failure() {
            tracing::warn!(target: "koru::accounts", %failure, "account operation failed");
        }
        self.sync_agent_accounts();
        self.sync_chat_accounts();
        self.invalidate_code_worktree_sessions();
        let mut refreshed = false;
        for kind in agent_accounts::take_provider_refreshes() {
            if let Ok(provider) = kind.parse() {
                self.refresh_managed_provider(provider);
                refreshed = true;
            }
        }
        if refreshed {
            self.refresh_new_bot_readiness();
        }
        true
    }

    /// **Each agent's accounts, for the chats' popovers**: the default
    /// marked in use — what a chat not made yet starts on — and each made
    /// chat's own account, which the chat marks instead.
    pub(super) fn chat_account_views(&self) -> Vec<koru_ai_ui::AgentAccountsView> {
        if !agent_accounts::available() {
            return Vec::new();
        }
        let registry = agent_accounts::registry();
        koru_agent_accounts::KINDS
            .iter()
            .map(|kind| {
                let prefix = format!("{kind}:chat:");
                let chats = registry
                    .pins
                    .iter()
                    .filter_map(|(key, pin)| {
                        Some((key.strip_prefix(&prefix)?.to_owned(), pin.clone()))
                    })
                    .collect();
                koru_ai_ui::AgentAccountsView {
                    key: (*kind).to_owned(),
                    choices: agent_accounts::picker_choices(
                        kind,
                        registry.active.get(*kind).map(String::as_str),
                    ),
                    chats: std::sync::Arc::new(chats),
                }
            })
            .collect()
    }

    /// Hand every chat — the pane's and every chat tab's, and chat tabs
    /// opened later — the accounts. A Bot tab's conversation follows its
    /// Bot's own holder (`Holder::Bot`), the same one the Bot worker runs on.
    pub(super) fn sync_chat_accounts(&mut self) -> bool {
        let views = self.chat_account_views();
        crate::ai_chat_view::set_agent_accounts(views.clone());
        let mut moved = self.ai_chat.set_agent_accounts(views.clone());
        moved |= self.each_tab_mut(|tab| match &mut tab.view {
            TabView::Bot(view) => {
                let bot_views = match view.bot() {
                    Some(bot) => {
                        agent_accounts::bot_chat_views(&bot.as_uuid().hyphenated().to_string())
                    }
                    None => views.clone(),
                };
                let banner = bot_allowance_banner(view.facts());
                view.conversation_mut().is_some_and(|chat| {
                    let a = chat.set_agent_accounts(bot_views);
                    let b = chat.set_allowance_banner(banner);
                    a || b
                })
            }
            other => other
                .chat_view_mut()
                .is_some_and(|chat| chat.set_agent_accounts(views.clone())),
        });
        moved
    }

    /// **The chats' popovers**: an open one asks for the usage it shows (at
    /// most once in five minutes per account), and an account chosen or
    /// the **+** pressed there is carried out. Answers whether anything
    /// changed.
    pub(super) fn maintain_chat_accounts(&mut self) -> bool {
        let mut shown_accounts: Vec<(String, Option<String>)> = Vec::new();
        if let Some(shown) = self.ai_chat.model_picker_shown_account() {
            shown_accounts.push(shown);
        }
        let mut requests: Vec<(
            Option<String>,
            Option<(String, Option<String>)>,
            koru_ai_ui::AccountRequest,
        )> = Vec::new();
        let mut banner_actions: Vec<(
            koru_ai_core::bots::BotId,
            koru_ai_core::ChatId,
            koru_ai_core::AiProviderId,
            koru_ai_ui::AllowanceBannerAction,
        )> = Vec::new();
        if let Some(request) = self.ai_chat.take_account_request() {
            requests.push((None, self.ai_chat.model_picker_shown_account(), request));
        }
        let mut banner_updated = false;
        self.each_tab_mut(|tab| {
            let bot = match &tab.view {
                TabView::Bot(view) => view.bot().map(|id| id.as_uuid().hyphenated().to_string()),
                _ => None,
            };
            if let TabView::Bot(view) = &mut tab.view {
                let facts = view.facts().cloned();
                let banner = bot_allowance_banner(facts.as_ref());
                if let Some(chat) = view.conversation_mut() {
                    banner_updated |= chat.set_allowance_banner(banner);
                    if let (Some(f), Some(action)) = (facts, chat.take_allowance_banner_action()) {
                        banner_actions.push((f.id, f.main_chat, f.provider, action));
                    }
                }
            }
            if let Some(view) = tab.view.chat_view_mut() {
                let shown = view.model_picker_shown_account();
                if let Some(shown) = &shown {
                    shown_accounts.push(shown.clone());
                }
                if let Some(request) = view.take_account_request() {
                    requests.push((bot, shown, request));
                }
            }
            // *Sign in to …* in a Bot's *Agent and model* card.
            if let TabView::Bot(view) = &mut tab.view
                && let Some(key) = view.take_sign_in_request()
            {
                requests.push((None, None, koru_ai_ui::AccountRequest::SignIn(key)));
            }
            false
        });
        // **Signing in needs no accounts service**: an agent without
        // accounts signs in through its own command.
        let mut changed = banner_updated;
        requests.retain(|(_, _, request)| match request {
            koru_ai_ui::AccountRequest::SignIn(key) => {
                changed |= self.sign_in_agent(key);
                false
            }
            _ => true,
        });
        if !agent_accounts::available() {
            return changed;
        }
        for shown in shown_accounts {
            agent_accounts::want_usage(&shown, false);
        }
        let mut switched = false;
        for (bot, shown, request) in requests {
            let applied = match request {
                // A Bot's conversation switches its Bot (`Holder::Bot`),
                // matching the Bot worker and *Agent and model* card; a made
                // ordinary chat switches alone (`Holder::Chat`); a chat not
                // made yet starts on the default, so that is what it changes.
                koru_ai_ui::AccountRequest::Switch { key, chat, account } => {
                    match switch_holder(bot.as_deref(), chat.as_deref()) {
                        Some(holder) => agent_accounts::switch(&key, holder, account.as_deref()),
                        None => agent_accounts::use_account(&key, account.as_deref()),
                    }
                }
                koru_ai_ui::AccountRequest::Add(key) => self.add_agent_account(&key),
                koru_ai_ui::AccountRequest::SignIn(_) => false,
                koru_ai_ui::AccountRequest::RefreshUsage(key) => {
                    // Refresh only the account currently shown for `key`
                    // (respecting any active `Retry-After` cooldown), not
                    // every account of `key`.
                    if let Some((_, account)) = shown.filter(|(k, _)| k == &key) {
                        agent_accounts::want_usage(&(key, account), true);
                    } else {
                        agent_accounts::want_active_usage(&key, true);
                    }
                    true
                }
            };
            switched |= applied;
            changed |= applied;
        }
        for (bot_id, main_chat, provider, action) in banner_actions {
            let applied = match action {
                koru_ai_ui::AllowanceBannerAction::AddAccount(kind) => {
                    self.add_agent_account(&kind)
                }
                koru_ai_ui::AllowanceBannerAction::Switch {
                    kind,
                    from_label,
                    target_account,
                    target_label,
                    rerun_missed,
                } => {
                    let existing = crate::bots::allowance::bot_exhaustion(bot_id, &provider);
                    let holder_id = bot_id.as_uuid().hyphenated().to_string();
                    let _ = agent_accounts::switch(
                        &kind,
                        koru_agent_accounts::Holder::Bot(&holder_id),
                        target_account.as_deref(),
                    );
                    crate::bots::allowance::hand_over_main_chats(vec![
                        crate::bots::allowance::HandoverTarget {
                            bot_id,
                            main_chat,
                            from_label,
                            to_label: target_label,
                            target_account,
                        },
                    ]);
                    if let Some((exhausted, routines)) = existing {
                        if rerun_missed && !routines.missed_routines.is_empty() {
                            crate::bots::allowance::rerun_missed_routines(routines.missed_routines);
                        }
                        crate::bots::allowance::clear_episode(&(
                            exhausted.kind,
                            exhausted.account_id,
                            exhausted.resets_at_ms,
                        ));
                    }
                    true
                }
            };
            switched |= applied;
            changed |= applied;
        }
        // `maintain_agent_accounts` ran earlier in this pass: push the new
        // selection back into the open picker (and any Settings tab) now so
        // this frame draws the moved checkmark instead of waiting for another
        // event.
        if switched {
            self.maintain_agent_accounts();
        }
        changed
    }

    /// *Use* on an account in Settings: the default new work starts on.
    pub(super) fn use_agent_account(&mut self, key: &str, account: Option<&str>) -> bool {
        agent_accounts::use_account(key, account)
    }

    /// *Add account*: its home, then its sign-in in the browser.
    pub(super) fn add_agent_account(&mut self, key: &str) -> bool {
        agent_accounts::add(key)
    }

    /// ***Sign in to …*** from any surface (New bot, Settings, model picker,
    /// Bot card): delegates to the shared local sign-in engine (`agent_sign_in`),
    /// running background browser OAuth where supported (Claude, Codex, Grok,
    /// Antigravity) and falling back to a tracked terminal tab for interactive
    /// CLIs (OpenCode, Kimi, Copilot, Devin, Muse).
    pub(super) fn sign_in_agent(&mut self, key: &str) -> bool {
        match crate::agent_sign_in::start(key) {
            crate::agent_sign_in::StartResult::StartedInBackground => {
                self.sync_agent_providers();
                true
            }
            crate::agent_sign_in::StartResult::NeedsTerminal => self.run_agent_sign_in(key),
            crate::agent_sign_in::StartResult::Unavailable => false,
        }
    }

    /// Explicit terminal fallback for signing in to `key` (e.g. if a
    /// background browser flow failed).
    pub(super) fn sign_in_agent_in_terminal(&mut self, key: &str) -> bool {
        crate::agent_sign_in::clear_failed(key);
        let opened = self.run_agent_sign_in(key);
        self.sync_agent_providers();
        opened
    }

    /// Open the browser URL captured by a running background sign-in for `key`.
    pub(super) fn open_agent_sign_in_page(&mut self, key: &str) -> bool {
        crate::agent_sign_in::open_page(key)
    }

    /// Cancel a running background sign-in for `key`.
    pub(super) fn cancel_agent_sign_in(&mut self, key: &str) -> bool {
        let cancelled = crate::agent_sign_in::cancel(key);
        if cancelled {
            self.sync_agent_providers();
        }
        cancelled
    }

    /// Update `key`'s local CLI through `koru-cli-updates` (the same path as
    /// *Settings → Agent providers*), falling back to its tracked terminal
    /// update command for CLIs not managed by `koru-cli-updates`.
    pub(super) fn update_agent(&mut self, key: &str) -> bool {
        if self.update_agent_cli_or_check(key) {
            self.sync_agent_providers();
            return true;
        }
        self.run_agent_update(key)
    }

    /// Fold background local sign-in updates (URL arrival, failure, finish)
    /// into Settings, providers readiness, and any standing *New bot* surface.
    pub(super) fn maintain_agent_sign_ins(&mut self) -> bool {
        let seen = Some(crate::agent_sign_in::generation());
        if seen == self.agent_sign_in_generation {
            return false;
        }
        self.agent_sign_in_generation = seen;
        let mut refreshed = false;
        for kind in crate::agent_sign_in::take_provider_refreshes() {
            if let Ok(provider) = kind.parse() {
                self.refresh_managed_provider(provider);
                refreshed = true;
            }
        }
        if refreshed {
            self.refresh_new_bot_readiness();
        }
        self.sync_agent_providers();
        true
    }

    /// *Sign in again*: in the browser, the account shut out of launches
    /// until it is checked.
    pub(super) fn sign_in_agent_account(&mut self, id: &str) -> bool {
        agent_accounts::sign_in_again(id)
    }

    /// *Remove*: the account and its login go.
    pub(super) fn remove_agent_account(&mut self, id: &str) -> bool {
        agent_accounts::remove(id);
        true
    }

    /// A name typed for an account.
    pub(super) fn rename_agent_account(&mut self, id: &str, name: &str) -> bool {
        agent_accounts::rename(id, name)
    }
}

/// The in-use account's limits, for its bars on the Settings page.
fn limits(who: &Who) -> Vec<AgentAccountLimit> {
    agent_accounts::limits(who)
        .0
        .into_iter()
        .map(|limit| AgentAccountLimit {
            label: limit.label,
            left: limit.left,
            words: limit.words,
            low: limit.low,
        })
        .collect()
}

/// What the agent's row adds to its status: *Work in use, 40% left*.
fn status_words(label: &str, who: &Who) -> String {
    let lang = crate::format::lang();
    let left = agent_accounts::usage(who)
        .and_then(|usage| usage.reading().cloned())
        .and_then(|reading| reading.windows.first().cloned())
        .map(|window| {
            fill(
                t(lang, Key::AgentAccountSessionLeft),
                &[&format!("{:.0}", window.left_percent())],
            )
        });
    match left {
        Some(left) => fill(t(lang, Key::AgentAccountStatusInUseLeft), &[label, &left]),
        None => fill(t(lang, Key::AgentAccountStatusInUse), &[label]),
    }
}

/// A row's detail: what it is, and — for one not in use, whose bars do not
/// show — how much of its plan is left.
fn detail(active: bool, what: &str, who: &Who) -> String {
    let lang = crate::format::lang();
    let mut parts: Vec<String> = Vec::new();
    if !what.is_empty() {
        parts.push(what.to_owned());
    }
    match agent_accounts::usage(who) {
        Some(usage) => match usage.reading() {
            Some(reading) if !reading.windows.is_empty() => {
                if !active {
                    parts.push(agent_accounts::usage_line(reading));
                }
            }
            _ if matches!(usage, Usage::Reading(_)) => {
                parts.push(t(lang, Key::AgentAccountUsageReading).to_owned());
            }
            _ => parts.push(t(lang, Key::AgentAccountUsageUnavailable).to_owned()),
        },
        None => {}
    }
    parts.join(" \u{b7} ")
}

/// Which account holder a picker switch targets: a Bot tab's conversation
/// pins the Bot (`Holder::Bot`), an ordinary made chat pins the chat
/// (`Holder::Chat`), and a chat not made yet changes the agent's default.
fn switch_holder<'a>(
    bot: Option<&'a str>,
    chat: Option<&'a str>,
) -> Option<koru_agent_accounts::Holder<'a>> {
    if let Some(bot) = bot {
        Some(koru_agent_accounts::Holder::Bot(bot))
    } else {
        chat.map(koru_agent_accounts::Holder::Chat)
    }
}

fn bot_allowance_banner(
    facts: Option<&crate::bots::view::BotFacts>,
) -> Option<koru_ai_ui::AllowanceBannerView> {
    let facts = facts?;
    if facts.paused || facts.archived || facts.trashed {
        return None;
    }
    let (exhausted, routines) = crate::bots::allowance::bot_exhaustion(facts.id, &facts.provider)?;
    crate::bots::allowance::ensure_bot_scanned(
        facts.id,
        (
            exhausted.kind.clone(),
            exhausted.account_id.clone(),
            exhausted.resets_at_ms,
        ),
    );
    Some(koru_ai_ui::AllowanceBannerView {
        kind: exhausted.kind,
        provider_name: exhausted.provider_name,
        account_id: exhausted.account_id,
        account_letter: exhausted.account_letter,
        account_label: exhausted.account_label,
        resets_at_ms: exhausted.resets_at_ms,
        resets_short: exhausted.resets_short,
        missed_routines: routines.missed_routines.len(),
        choices: exhausted.choices,
        has_ready_alternative: exhausted.has_ready_alternative,
    })
}

#[cfg(test)]
mod tests {
    use super::switch_holder;
    use koru_agent_accounts::Holder;

    #[test]
    fn bot_conversation_switch_targets_the_bot_holder_not_the_thread() {
        assert_eq!(
            switch_holder(Some("bot-1"), Some("thread-9")),
            Some(Holder::Bot("bot-1"))
        );
        assert_eq!(
            switch_holder(None, Some("chat-2")),
            Some(Holder::Chat("chat-2"))
        );
        assert_eq!(switch_holder(None, None), None);
    }
}
