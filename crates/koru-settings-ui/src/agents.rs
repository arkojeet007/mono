// SPDX-License-Identifier: MPL-2.0

//! **Coding → Agent runtimes**: which coding agents Koru shows, whether
//! their CLIs are ready, and where a new chat starts.
//!
//! The *Default agent* card first — *Auto* and one chip per agent that is on,
//! each with its mark, and a note when the chosen agent cannot be had. Then
//! the *Default permission for new chats* card — two segmented controls, the
//! supported agents' *Manual · Auto · Yolo* and the other agents' *Manual ·
//! Yolo*, and a sentence saying plainly what each means. Then one row per
//! agent the host lists — its brand mark and name, its status in plain words,
//! a *Setup guide ↗* link, an *Install* button when the agent (or the program
//! its chats run through) is missing and the host knows the vendor's install
//! command, an *Update* button when its CLI is behind its channel, and its
//! switch — under a card that says what a
//! switch does and offers *Refresh status*, and a title that offers *Restore
//! defaults*. The host owns everything here (the agent list, the existing
//! readiness checks, the stored settings), so every press is a
//! [`Request`](crate::Request) and the page only draws what it was given.

use koru_i18n::{Key, Lang, t};
use koru_settings::AgentPermission;

use crate::action::Action;
use crate::page::{BarLaid, Builder};
use crate::state::{AgentAccounts, AgentDefaults, AgentProviderRow};

/// **The agents' accounts as the page draws them** (agent-accounts): the
/// host's, which agent's show under its row, and which account's name is
/// being edited.
pub(crate) struct Accounts<'a> {
    pub(crate) agents: &'a [AgentAccounts],
    pub(crate) open: Option<&'a str>,
    pub(crate) renaming: Option<&'a str>,
}

/// Lay the page's content out under its title.
pub(crate) fn lay_out(
    b: &mut Builder<'_>,
    lang: Lang,
    rows: &[AgentProviderRow],
    defaults: &AgentDefaults,
    accounts: &Accounts<'_>,
) {
    default_agent(b, lang, rows, defaults);
    permissions(b, lang, defaults);
    let on = rows.iter().filter(|row| row.on).count();
    b.caption_with_link(
        t(lang, Key::SettingsEnabledAgents),
        t(lang, Key::SettingsRefreshAgentStatus),
        Action::RefreshAgentStatus,
    );
    b.card(None);
    b.row_text(
        &koru_i18n::fill(
            t(lang, Key::SettingsAgentsEnabledCount),
            &[&on.to_string(), &rows.len().to_string()],
        ),
        Some(t(lang, Key::SettingsEnabledAgentsHint)),
    );
    for (index, row) in rows.iter().enumerate() {
        b.next_row_draggable(index);
        b.next_row_mark(&row.key);
        if let Some(guide) = row.guide {
            b.next_row_link(
                t(lang, Key::SettingsAgentSetupGuide),
                Action::AgentGuide(guide),
            );
        }
        let mine = accounts
            .agents
            .iter()
            .find(|agent| agent.key == row.key)
            .filter(|_| row.on);
        let mut status = status_words(lang, row);
        if let Some(extra) = mine.and_then(|agent| agent.status.as_deref()) {
            status = koru_i18n::fill(t(lang, Key::SettingsAgentStatusDetail), &[&status, extra]);
        }
        let switch = Action::AgentEnabled(row.key.clone(), !row.on);
        // **An agent with accounts** (agent-accounts; the user's design
        // *5 · Settings, Agent runtimes*): *N accounts* before the switch,
        // and its accounts in a panel under the row while open.
        if let Some(agent) = mine {
            let open = accounts.open == Some(agent.key.as_str());
            let count = agent.rows.len();
            let words = if count == 1 {
                t(lang, Key::AgentAccountCountOne).to_owned()
            } else {
                koru_i18n::fill(t(lang, Key::AgentAccountCount), &[&count.to_string()])
            };
            let button = if row.install {
                Some((
                    t(lang, Key::SettingsAgentInstall),
                    Action::InstallAgent(row.key.clone()),
                ))
            } else if row.update.as_ref().is_some_and(|update| !update.running) {
                Some((
                    t(lang, Key::AgentCliUpdate),
                    Action::UpdateAgent(row.key.clone()),
                ))
            } else if row.sign_in.as_ref().is_some_and(|s| !s.signing_in) {
                Some((
                    t(lang, Key::SettingsAgentSignIn),
                    Action::SignInAgent(row.key.clone()),
                ))
            } else {
                None
            };
            b.row_disclosure_toggle(
                &row.name,
                Some(&status),
                (&words, open, Action::ToggleAgentAccounts(agent.key.clone())),
                button,
                row.on,
                switch,
            );
            if open {
                account_panel(b, lang, agent, accounts.renaming);
            }
            continue;
        }
        // *Install* / *Update* / *Sign in* sit before the switch, so every
        // switch on the page stays at the card's right edge.
        if let Some(sign_in) = row.sign_in.filter(|s| s.signing_in) {
            let mut buttons = Vec::new();
            if sign_in.sign_in_page {
                buttons.push((
                    t(lang, Key::AgentAccountOpenSignIn).to_owned(),
                    Action::OpenAgentSignIn(row.key.clone()),
                    koru_ui::ActionStyle::Secondary,
                ));
            }
            buttons.push((
                t(lang, Key::AgentAccountCancelSignIn).to_owned(),
                Action::CancelAgentSignIn(row.key.clone()),
                koru_ui::ActionStyle::Ghost,
            ));
            b.row_buttons_toggle(&row.name, Some(&status), buttons, row.on, switch);
        } else if row.install {
            b.row_button_toggle(
                &row.name,
                Some(&status),
                (
                    t(lang, Key::SettingsAgentInstall),
                    Action::InstallAgent(row.key.clone()),
                ),
                row.on,
                switch,
            );
        } else if row.update.as_ref().is_some_and(|update| !update.running) {
            // *Update* sits where *Install* does, for the same reason. An
            // agent that is missing is offered *Install* instead: there is
            // nothing of it here to update.
            b.row_button_toggle(
                &row.name,
                Some(&status),
                (
                    t(lang, Key::AgentCliUpdate),
                    Action::UpdateAgent(row.key.clone()),
                ),
                row.on,
                switch,
            );
        } else if row.sign_in.is_some() {
            b.row_button_toggle(
                &row.name,
                Some(&status),
                (
                    t(lang, Key::SettingsAgentSignIn),
                    Action::SignInAgent(row.key.clone()),
                ),
                row.on,
                switch,
            );
        } else {
            b.row_toggle(&row.name, Some(&status), row.on, switch);
        }
    }
    b.note(&order_hint(lang));
}

/// **An agent's accounts, in the panel under its row** (agent-accounts):
/// each account with its tile and name, the one in use tagged with its
/// limits under it, the others with how much they have left and *Use*;
/// *Rename* and *Remove* on an account added in Koru, *Sign in again* on
/// one whose login is gone, *Open sign-in page* and *Cancel* while one
/// signs in; then *Add account*, and what using an account means.
fn account_panel(b: &mut Builder<'_>, lang: Lang, agent: &AgentAccounts, renaming: Option<&str>) {
    use koru_ui::ActionStyle::{Ghost, Secondary};
    for row in &agent.rows {
        b.next_row_inset();
        b.next_row_tile(
            &row.letter,
            row.color
                .as_deref()
                .and_then(koru_draw::theme::workspace_color),
        );
        if row.active {
            b.next_row_tag(t(lang, Key::AgentAccountActive));
            b.next_row_bars(
                row.limits
                    .iter()
                    .map(|limit| BarLaid {
                        label: limit.label.clone(),
                        left: limit.left,
                        words: limit.words.clone(),
                        low: limit.low,
                    })
                    .collect(),
            );
        }
        let edit_id = row
            .id
            .clone()
            .unwrap_or_else(|| format!("default:{}", agent.key));
        if Some(edit_id.as_str()) == renaming {
            b.next_row_editor();
        }
        let use_it = Action::UseAgentAccount(agent.key.clone(), row.id.clone());
        let mut buttons = Vec::new();
        match &row.id {
            // *Default*, the CLI's own login: *Use*, *Rename* (name + color),
            // and — while another account is in use — *Remove*.
            None => {
                if !row.active {
                    buttons.push((t(lang, Key::AgentAccountUse).to_owned(), use_it, Secondary));
                }
                buttons.push((
                    t(lang, Key::AgentAccountRename).to_owned(),
                    Action::RenameAgentAccount(edit_id.clone()),
                    Ghost,
                ));
                if !row.active {
                    buttons.push((
                        t(lang, Key::AgentAccountRemove).to_owned(),
                        Action::RemoveDefaultLogin(agent.key.clone()),
                        Ghost,
                    ));
                }
            }
            Some(id) => {
                if row.signing_in {
                    if row.sign_in_page {
                        buttons.push((
                            t(lang, Key::AgentAccountOpenSignIn).to_owned(),
                            Action::OpenAccountSignIn(id.clone()),
                            Secondary,
                        ));
                    }
                    buttons.push((
                        t(lang, Key::AgentAccountCancelSignIn).to_owned(),
                        Action::CancelAccountSignIn(id.clone()),
                        Ghost,
                    ));
                } else {
                    if row.needs_sign_in {
                        buttons.push((
                            t(lang, Key::AgentAccountSignInAgain).to_owned(),
                            Action::SignInAgentAccount(id.clone()),
                            Secondary,
                        ));
                    } else if row.usable && !row.active {
                        buttons.push((t(lang, Key::AgentAccountUse).to_owned(), use_it, Secondary));
                    }
                    if row.usable {
                        buttons.push((
                            t(lang, Key::AgentAccountRename).to_owned(),
                            Action::RenameAgentAccount(id.clone()),
                            Ghost,
                        ));
                    }
                    buttons.push((
                        t(lang, Key::AgentAccountRemove).to_owned(),
                        Action::RemoveAgentAccount(id.clone()),
                        Ghost,
                    ));
                }
            }
        }
        b.row_buttons(&row.label, Some(&row.detail), buttons);
        // **Its colour, while it is edited** (2026-11-30): the workspace
        // colours, the same swatches the profile and workspace pickers offer.
        if Some(edit_id.as_str()) == renaming {
            b.next_row_inset();
            b.row_swatches(
                t(lang, Key::AgentAccountColor),
                None,
                koru_draw::theme::workspace_color_names()
                    .into_iter()
                    .map(|name| {
                        (
                            Action::AgentAccountColor(edit_id.clone(), name),
                            koru_draw::theme::workspace_color(name),
                            row.color.as_deref() == Some(name),
                        )
                    })
                    .collect(),
            );
        }
    }
    if agent.default_hidden {
        b.next_row_inset();
        b.row_button(
            &koru_i18n::fill(t(lang, Key::AgentAccountDefaultHidden), &[&agent.name]),
            None,
            Action::ShowDefaultLogin(agent.key.clone()),
            t(lang, Key::AgentAccountShow),
        );
    }
    b.next_row_inset();
    b.row_button(
        &koru_i18n::fill(t(lang, Key::AgentAccountAddHint), &[&agent.name]),
        None,
        Action::AddAgentAccount(agent.key.clone()),
        t(lang, Key::AgentAccountAdd),
    );
    b.next_row_inset();
    b.row_text(t(lang, Key::AgentAccountsHint), None);
}

/// The row's sentence: its readiness, live sign-in progress, and — when its
/// CLI is behind its channel — that an update is there, or that one is running.
fn status_words(lang: Lang, row: &AgentProviderRow) -> String {
    if let Some(sign_in) = row.sign_in {
        if sign_in.signing_in {
            return t(lang, Key::AgentAccountSigningIn).to_owned();
        }
        if sign_in.failed {
            return koru_i18n::fill(t(lang, Key::AgentSignInFailed), &[&row.name]);
        }
    }
    let status = row.status.words(lang);
    match &row.update {
        Some(update) if update.running => {
            koru_i18n::fill(t(lang, Key::AgentCliUpdating), &[&row.name])
        }
        Some(update) => koru_i18n::fill(
            t(lang, Key::SettingsAgentStatusDetail),
            &[
                &status,
                &koru_i18n::fill(
                    t(lang, Key::SettingsAgentUpdateAvailable),
                    &[&update.installed, &update.latest],
                ),
            ],
        ),
        None => status,
    }
}

/// How to move an agent: by its handle, or with the move chords the editor's
/// blocks use — named through the shortcut registry, and left out when the
/// person has turned chord hints off.
fn order_hint(lang: Lang) -> String {
    let chord = |id| koru_keys::show_hint(id, koru_keys::Section::Guide);
    match (
        chord(koru_keys::ShortcutId::MoveRowUp),
        chord(koru_keys::ShortcutId::MoveRowDown),
    ) {
        (Some(up), Some(down)) => {
            koru_i18n::fill(t(lang, Key::SettingsAgentOrderHint), &[&up, &down])
        }
        _ => t(lang, Key::SettingsAgentOrderHintNoKeys).to_owned(),
    }
}

/// **Default agent**: *Auto* — the last agent used — and one chip per agent
/// that is on, in the page's order, each with its mark. The chosen agent's
/// chip is the selected one; with none, or one that is turned off and so has
/// no chip, *Auto* is. The host's note says when the choice falls back.
fn default_agent(
    b: &mut Builder<'_>,
    lang: Lang,
    rows: &[AgentProviderRow],
    defaults: &AgentDefaults,
) {
    let chosen = defaults
        .agent
        .as_deref()
        .filter(|key| rows.iter().any(|row| row.on && row.key == *key));
    let mut chips = vec![(
        Action::DefaultAgent(None),
        t(lang, Key::SettingsDefaultAgentAuto).to_owned(),
        None,
        chosen.is_none(),
    )];
    chips.extend(rows.iter().filter(|row| row.on).map(|row| {
        (
            Action::DefaultAgent(Some(row.key.clone())),
            row.name.clone(),
            Some(row.key.clone()),
            chosen == Some(row.key.as_str()),
        )
    }));
    b.card(Some(t(lang, Key::SettingsDefaultAgent)));
    b.row_chips(chips);
    b.note(t(lang, Key::SettingsDefaultAgentHint));
    if let Some(note) = &defaults.agent_note {
        b.note(note);
    }
}

/// **Default permission for new chats**: the supported agents' three
/// choices, the other agents' two, and the sentence that says what they
/// mean — *Yolo* in so many words.
fn permissions(b: &mut Builder<'_>, lang: Lang, defaults: &AgentDefaults) {
    let choice = |other: bool, permission: AgentPermission, current: AgentPermission| {
        let words = match permission {
            AgentPermission::Manual => Key::SettingsPermissionManual,
            AgentPermission::Auto => Key::SettingsPermissionAuto,
            AgentPermission::Yolo => Key::SettingsPermissionYolo,
        };
        (
            Action::AgentPermission(other, permission),
            t(lang, words).to_owned(),
            permission == current,
        )
    };
    b.card(Some(t(lang, Key::SettingsDefaultPermission)));
    if defaults.permission == AgentPermission::Yolo {
        b.next_row_danger_note(t(lang, Key::SettingsPermissionYoloWarning));
    }
    b.row_choice(
        t(lang, Key::SettingsSupportedAgents),
        Some(t(lang, Key::SettingsSupportedAgentsHint)),
        AgentPermission::ALL
            .iter()
            .map(|permission| choice(false, *permission, defaults.permission))
            .collect(),
    );
    if defaults.permission_other == AgentPermission::Yolo {
        b.next_row_danger_note(t(lang, Key::SettingsPermissionYoloWarning));
    }
    b.row_choice(
        t(lang, Key::SettingsOtherAgents),
        Some(t(lang, Key::SettingsOtherAgentsHint)),
        [AgentPermission::Manual, AgentPermission::Yolo]
            .into_iter()
            .map(|permission| choice(true, permission, defaults.permission_other))
            .collect(),
    );
    b.note(t(lang, Key::SettingsDefaultPermissionHint));
}

/// The title's page-wide action.
pub(crate) fn title_button(lang: Lang) -> (&'static str, Action) {
    (
        t(lang, Key::SettingsRestoreDefaults),
        Action::RestoreAgentDefaults,
    )
}

#[cfg(test)]
mod tests;
