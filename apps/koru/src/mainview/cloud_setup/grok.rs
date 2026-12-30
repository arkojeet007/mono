// SPDX-License-Identifier: MPL-2.0
//! Revalidate the selected main chat after consent and before starting the VM.
use super::{Bot, Check, MainView, check_request, request};
use crate::cloud_desktop::words::{self, word};
use koru_ai_core::bots::BotChatPurpose;
#[cfg(not(test))]
use koru_ai_core::bots::{BotCommand, BotResponse};
use koru_api_client::bot_threads as thread;
use std::sync::mpsc::{self, TryRecvError};
use uuid::Uuid;

type Result<T> = std::result::Result<T, &'static str>;
const CHANGED: &str = "The bot or workspace changed. Try moving it again.";
const CHOOSE_MODEL: &str =
    "Choose the model for this Bot in its main chat, then select Move to cloud again.";
const UNAVAILABLE: &str = "Could not read the Bot’s conversation and Routines. Try again.";

enum Action {
    Route { local_vm: bool },
    Confirmed(String, bool, Option<Uuid>),
}

pub(in crate::mainview) struct Pending {
    action: Action,
    tab: u64,
    selected: Box<Bot>,
    profile: Uuid,
    result: mpsc::Receiver<Result<(String, Vec<koru_agent_wire::BotPod>)>>,
}

#[cfg(not(test))]
pub(super) fn load_pods((scope, account): (u64, String)) -> Option<Vec<koru_agent_wire::BotPod>> {
    use std::{os::windows::process::CommandExt, process::Command};
    let exe = std::env::current_exe()
        .ok()?
        .with_file_name("koru-bot-session.exe");
    let mut cmd = Command::new(exe);
    cmd.arg("pods")
        .arg(scope.to_string())
        .arg(account)
        .creation_flags(0x08000000);
    crate::cloud_desktop::routes::apply_bot_session_env(&mut cmd);
    let output = cmd.output().ok()?;
    if !output.status.success() {
        return None;
    }
    std::str::from_utf8(&output.stdout)
        .ok()?
        .lines()
        .map(|line| serde_json::from_str(line).ok())
        .collect()
}

fn destinations(
    dialog: koru_ui::Confirm,
    pods: Vec<koru_agent_wire::BotPod>,
    modes: MoveModes,
) -> Result<(koru_ui::Confirm, Vec<Uuid>)> {
    use crate::bots::cloud_pods::overlap::{
        format_disk_gb, pod_capacity_line, pod_desktop_full, pod_is_full, pod_low_disk,
    };
    use koru_i18n::{Key, t};
    let lang = crate::format::lang();
    let mut ids = Vec::new();
    let mut rows = Vec::new();
    let mut any_full: Option<(String, u16, u16, Option<u32>)> = None;
    let mut any_desktop_full: Option<String> = None;
    for pod in pods {
        let full = pod_is_full(&pod);
        let desktop_full = pod_desktop_full(&pod);
        let unavailable =
            pod.status != "online" || full || (modes == MoveModes::Desktop && desktop_full);
        let id = Uuid::parse_str(&pod.id)
            .ok()
            .filter(|id| !id.is_nil() && id.to_string() == pod.id)
            .ok_or(word(&words::PODS_FAILED))?;
        if ids.last().is_some_and(|previous| *previous >= id) {
            return Err(word(&words::PODS_FAILED));
        }
        ids.push(id);
        if full && any_full.is_none() {
            let hosted = crate::bots::cloud_pods::overlap::pod_hosted_count(&pod);
            let limit = pod.hosted_limit.unwrap_or(hosted);
            let low_disk_mb = pod_low_disk(&pod).then(|| pod.disk_free_mb.unwrap_or(0));
            any_full = Some((pod.name.clone(), hosted, limit, low_disk_mb));
        }
        if pod.status == "online" && !full && desktop_full && any_desktop_full.is_none() {
            any_desktop_full = Some(pod.name.clone());
        }
        let region = pod.region.to_ascii_uppercase();
        let has_capacity =
            pod.hosted_limit.is_some() || pod.active_limit.is_some() || pod.disk_free_mb.is_some();
        let label = if has_capacity
            && (pod.status == "online" || full)
            && let Some(cap) = pod_capacity_line(lang, &pod)
        {
            if full {
                format!(
                    "{} · {} · {region} · {cap}",
                    pod.name,
                    word(&words::POD_FULL)
                )
            } else if desktop_full && modes == MoveModes::Desktop {
                format!(
                    "{} · {} · {region} · {cap}",
                    pod.name,
                    word(&words::NO_DESKTOP)
                )
            } else {
                format!("{} · {region} · {cap}", pod.name)
            }
        } else {
            let status = match pod.status.as_str() {
                "online" if desktop_full && modes == MoveModes::Desktop => word(&words::NO_DESKTOP),
                "online" if desktop_full => "Light",
                "online" => word(&words::POD_ONLINE),
                "offline" => word(&words::POD_OFFLINE),
                "held" => word(&words::POD_HELD),
                "full" => word(&words::POD_FULL),
                _ => word(&words::POD_UNAVAILABLE),
            };
            format!("{} · {status} · {region} · {}", pod.name, &pod.id[..8])
        };
        rows.push((
            label,
            if unavailable {
                0
            } else if !desktop_full && modes == MoveModes::Both {
                2
            } else {
                1
            },
        ));
    }
    if ids.is_empty() {
        return Err(word(&words::NO_PODS));
    }
    let all_unavailable = rows.iter().all(|(_, available)| *available == 0);
    let mut dialog = dialog
        .with_review_picker(
            1,
            rows,
            t(lang, Key::Back),
            t(lang, Key::BotsReviewSkipToNext),
        )
        .with_review_picker_action(format!("+ {}", t(lang, Key::CloudPodsAddAnotherPod)));
    if all_unavailable && let Some((pod_name, hosted, limit, low_disk_mb)) = any_full {
        let notice = if let Some(free_mb) = low_disk_mb {
            let free = format_disk_gb(free_mb);
            format!(
                "{}. {}",
                koru_i18n::fill(t(lang, Key::CloudPodsLowDiskWarning), &[&pod_name]),
                koru_i18n::fill(t(lang, Key::CloudPodsLowDiskBody), &[&pod_name, &free])
            )
        } else {
            let hosted_s = hosted.to_string();
            let limit_s = limit.to_string();
            format!(
                "{}. {}",
                koru_i18n::fill(t(lang, Key::CloudPodsPodFullWarning), &[&pod_name]),
                koru_i18n::fill(
                    t(lang, Key::CloudPodsPodFullBody),
                    &[&pod_name, &hosted_s, &limit_s]
                )
            )
        };
        dialog = dialog
            .append_review_notice(&notice)
            .with_alternative(format!("+ {}", t(lang, Key::CloudPodsAddPod)));
    } else if modes == MoveModes::Both
        && let Some(pod_name) = any_desktop_full
    {
        dialog = dialog
            .with_disabled_choice_action(word(&words::UPGRADE_POD))
            .append_review_notice(&koru_i18n::fill(
                t(lang, Key::CloudPodsDesktopFullNotice),
                &[&pod_name],
            ));
    }
    Ok((dialog, ids))
}

// Never forward titles, content, page references, account IDs or paths. Use
// the main conversation's effective model, which can override Bot defaults.
fn selector(bot: &Bot, profile: Uuid, s: &thread::Snapshot, routines: usize) -> Result<String> {
    let chat = &s.conversation.chat;
    if s.conversation.label.bot_id != bot.id
        || s.conversation.label.purpose != BotChatPurpose::Main
        || chat.id != bot.main_chat
        || chat.profile_id.map(|id| id.as_uuid()) != Some(profile)
        || chat.id.as_uuid().is_nil()
        || s.paused != bot.paused
        || s.origin.is_some()
        || !super::can_move(bot.config.model.provider.as_str())
        || routines > 16
    {
        return Err(CHANGED);
    }
    if !s.turns.is_empty() || s.waiting_messages != 0 {
        return Err(
            "Your bot is still working here. Wait for the reply, then choose Move to cloud.",
        );
    }
    if chat.current_model.provider != bot.config.model.provider {
        return Err("The main conversation uses a different runtime.");
    }
    let kind = super::runtime(chat.current_model.provider.as_str()).ok_or(CHANGED)?;
    let model = chat.current_model.requested_model.as_str();
    if (kind == "opencode"
        && !model.split_once('/').is_some_and(|(integration, id)| {
            !integration.is_empty()
                && !integration.starts_with('-')
                && !id.is_empty()
                && integration
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        }))
        || (kind == "antigravity" && model == "default")
    {
        return Err(CHOOSE_MODEL);
    }
    let mut effective = bot.clone();
    effective.config.model = chat.current_model.clone();
    let selection = request(&effective)?;
    let check = check_request(&effective, profile, bot.home_workspace.as_uuid())?;
    let scope = check.split('.').nth(1).ok_or(CHANGED)?;
    let encoded = selection.rsplit('.').next().ok_or(CHANGED)?;
    let mut digest = blake3::Hasher::new_derive_key("Koru Grok preparation v1");
    digest.update(check.as_bytes());
    digest.update(chat.id.as_uuid().as_bytes());
    digest.update(&s.settings_revision.to_le_bytes());
    digest.update(&s.head_sequence.to_le_bytes());
    digest.update(&(routines as u64).to_le_bytes());
    Ok(format!(
        "g1.{scope}.{kind}.{encoded}.{}.{}.{routines}",
        digest.finalize().to_hex(),
        s.head_sequence
    ))
}

// Restrict the local preview to a single idle test conversation. The
// operator still requires explicit consent and a prepared guest sign-in.
fn route_request(bot: &Bot, selection: &str) -> Result<String> {
    if bot.paused {
        return Err("Resume your bot before moving it.");
    }
    let thread = bot.main_chat.as_uuid().simple();
    let (payload, count) = selection
        .strip_prefix("g1.")
        .and_then(|s| s.rsplit_once('.'))
        .ok_or(CHANGED)?;
    // Only shared hosting has a verified Routine handoff. The selector digest
    // still binds the count. The helper verifies all rows under the placement lock.
    let prefix = match count.parse::<usize>() {
        Ok(0) => "m1",
        Ok(1..=16) => "s1",
        _ => return Err(CHANGED),
    };
    Ok(format!("{prefix}.{thread}.{payload}.0"))
}

#[cfg(not(test))]
fn read(bot: &Bot, profile: Uuid) -> Result<String> {
    let root = crate::search::gateway_root();
    let client = crate::bots::link::connect(root.as_deref()).ok_or(UNAVAILABLE)?;
    let ai = client.ai();
    let conversation = || match ai.bot_thread(&thread::Command::Read {
        thread: bot.main_chat,
    }) {
        Ok(thread::Response::Read { snapshot }) => Ok(snapshot),
        _ => Err(UNAVAILABLE),
    };
    // A failed session can leave an interrupted turn. Permit return only
    // for an already held route, even if that turn prevents a new move.
    {
        let root = crate::cloud_desktop::routes::active_root().ok_or(UNAVAILABLE)?;
        let ticket = koru_agent_accounts::cloud_routes::state_dir(&root)
            .join(format!("vm-{}.json", bot.id.as_uuid().simple()));
        if ticket.try_exists().map_err(|_| UNAVAILABLE)? {
            return Ok(format!("r1.{}", bot.id.as_uuid().simple()));
        }
    }
    let snapshot = conversation()?;
    let BotResponse::Routines { page } = ai
        .bots(&BotCommand::ReadRoutines {
            bot_id: bot.id,
            after_schedule: None,
            limit: 16,
        })
        .map_err(|_| UNAVAILABLE)?
    else {
        return Err(UNAVAILABLE);
    };
    if page.bot_id != bot.id || page.bot_revision != bot.revision {
        return Err(CHANGED);
    }
    if page.next_schedule.is_some() {
        return Err("This preview can move up to 16 Routines per bot.");
    }
    let BotResponse::Bot { bot: current } = ai
        .bots(&BotCommand::Read { bot_id: bot.id })
        .map_err(|_| UNAVAILABLE)?
    else {
        return Err(UNAVAILABLE);
    };
    if &current != bot {
        return Err(CHANGED);
    }
    // Thread settings and activity can change without a new Bot revision.
    let first = selector(bot, profile, &snapshot, page.items.len())?;
    let latest = conversation()?;
    if latest.team_paused
        || latest
            .participants
            .iter()
            .any(|p| p.bot != bot.id.as_uuid())
    {
        return Err("Choose an active bot in a one-on-one conversation.");
    }
    if first != selector(bot, profile, &latest, page.items.len())? {
        return Err(CHANGED);
    }
    let mut route = route_request(bot, &first)?;
    if let Some(kind @ ("claude" | "codex" | "grok")) = route.split('.').nth(3) {
        if let Some(tools) = available_tools(kind) {
            route.push_str(".catalog:");
            route.push_str(&tools);
        }
    }
    Ok(route)
}

#[derive(serde::Deserialize)]
struct Offer {
    id: String,
    label: String,
}

#[cfg(not(test))]
fn available_tools(kind: &str) -> Option<String> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    let exe = std::env::current_exe()
        .ok()?
        .with_file_name("koru-bot-session.exe");
    let mut cmd = Command::new(exe);
    cmd.args(["move-tools", kind])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(0x08000000);
    crate::cloud_desktop::routes::apply_bot_session_env(&mut cmd);
    let out = cmd.output().ok()?;
    if !out.status.success() || out.stdout.len() > 65536 {
        return None;
    }
    String::from_utf8(out.stdout).ok()
}

// Display text stays inside the dialog. Only checked, validated IDs reach the helper.
fn catalog(selection: &str) -> (&str, Vec<Offer>) {
    let Some((base, json)) = selection.split_once(".catalog:") else {
        return (selection, vec![]);
    };
    let rows = serde_json::from_str::<Vec<Offer>>(json).unwrap_or_default();
    if rows.iter().filter(|r| !r.id.is_empty()).count() > 64
        || rows.iter().any(|row| {
            !(row.id.is_empty()
                || row.id == "koru"
                || row.id.strip_prefix('x').is_some_and(|id| {
                    id.len() == 32
                        && id
                            .bytes()
                            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                }))
                || row.label.is_empty()
                || row.label.chars().count() > 64
                || row.label.chars().any(char::is_control)
        })
    {
        return (base, vec![]);
    }
    (base, rows)
}

fn matches_consent(expected: &str, available: &str) -> bool {
    let (latest, offered) = catalog(available);
    let (base, ids) = expected
        .split_once(".tools-")
        .map_or((expected, None), |(base, ids)| (base, Some(ids)));
    let expected = if base.starts_with("s1.") {
        base.strip_suffix(".light").unwrap_or(base)
    } else {
        base
    };
    // A shared-only selection must stay on that destination after confirmation.
    let normalized = expected
        .strip_prefix("a1.")
        .or_else(|| expected.strip_prefix("s1."))
        .filter(|_| latest.starts_with("m1."))
        .map(|rest| format!("m1.{rest}"));
    let expected = normalized.as_deref().unwrap_or(expected);
    let Some(ids) = ids else {
        return expected == latest;
    };
    expected == latest
        && ids
            .split('-')
            .all(|id| !id.is_empty() && offered.iter().any(|r| r.id == id))
}

fn light_selection(chosen: &str) -> String {
    let (base, suffix) = chosen.split_at(chosen.find(".tools-").unwrap_or(chosen.len()));
    format!("{base}.light{suffix}")
}

/// Reuse the destination the user picked only while that exact Pod can still
/// accept the chosen mode. PC tool grants are specific to individual bots.
fn batch_selection(
    selection: &str,
    pods: &[koru_agent_wire::BotPod],
    pod: Uuid,
    light: bool,
    modes: MoveModes,
) -> Result<String> {
    let id = pod.to_string();
    let available = pods.iter().any(|p| {
        p.id == id
            && p.status == "online"
            && !crate::bots::cloud_pods::overlap::pod_is_full(p)
            && (light || !crate::bots::cloud_pods::overlap::pod_desktop_full(p))
    });
    let supported = matches!(
        (light, modes),
        (_, MoveModes::Both) | (true, MoveModes::Light) | (false, MoveModes::Desktop)
    );
    if !available || !supported {
        return Err("The selected Pod has no available slot for this mode.");
    }
    let base = catalog(selection).0;
    Ok(if light {
        light_selection(base)
    } else {
        base.to_owned()
    })
}

fn select_tools(selection: &str, dialog: &koru_ui::Confirm) -> String {
    let (base, offered) = catalog(selection);
    let chosen: Vec<_> = dialog
        .selected_options()
        .filter_map(|i| offered.get(i).map(|r| r.id.as_str()))
        .filter(|id| !id.is_empty())
        .collect();
    if chosen.is_empty() {
        base.to_owned()
    } else {
        format!("{base}.tools-{}", chosen.join("-"))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::mainview) enum MoveModes {
    LocalVm,
    Desktop,
    Light,
    Both,
}

impl MoveModes {
    fn for_route(selection: &str, remote: bool, light: bool, desktop_full: bool) -> Self {
        if selection.starts_with("s1.") && light {
            if desktop_full {
                Self::Light
            } else {
                Self::Both
            }
        } else if selection.starts_with("m1.") && !remote {
            Self::LocalVm
        } else {
            Self::Desktop
        }
    }

    pub(in crate::mainview) fn choose(
        self,
        selection: &str,
        dialog: &koru_ui::Confirm,
        alternative: bool,
    ) -> Option<String> {
        if alternative && self != Self::Both {
            return None;
        }
        let chosen = select_tools(selection, dialog);
        let light = self == Self::Both && dialog.review_choice() == Some(0);
        Some(if alternative || light || self == Self::Light {
            light_selection(&chosen)
        } else {
            chosen
        })
    }
}

fn move_dialog(name: &str, selection: &str, modes: MoveModes) -> koru_ui::Confirm {
    review_move(name, selection, modes, None)
}

fn review_move(
    name: &str,
    selection: &str,
    modes: MoveModes,
    pod: Option<(&str, &str)>,
) -> koru_ui::Confirm {
    let (_, offered) = catalog(selection);
    let disabled = offered
        .iter()
        .enumerate()
        .filter_map(|(i, r)| r.id.is_empty().then_some(i))
        .collect();
    if let Some((workspace, account)) = pod {
        use koru_i18n::{Key, fill, t};
        let lang = crate::format::lang();
        let light = ("Light".into(), word(&words::LIGHT).into());
        let desktop = ("Desktop".into(), word(&words::DESKTOP).into());
        let (choices, selected) = match modes {
            MoveModes::Both => (vec![light, desktop], 1),
            MoveModes::Light => (vec![light], 0),
            MoveModes::Desktop => (vec![desktop], 0),
            MoveModes::LocalVm => unreachable!("a local VM is not an account Pod"),
        };
        let source = fill(word(&words::SOURCE), &[workspace]);
        let mut lines = vec![word(&words::EFFECT)];
        if modes == MoveModes::Light {
            lines.push(word(&words::FULL));
        }
        if !offered.is_empty() {
            lines.push(word(&words::TOOL_WARNING));
        }
        let action = if name.chars().count() <= 22 {
            fill(word(&words::MOVE), &[name])
        } else {
            word(&words::MOVE_BOT).into()
        };
        return koru_ui::Confirm::asking(
            fill(word(&words::MOVE_TITLE), &[name]),
            source,
            action,
            t(lang, Key::RunCancelAction),
        )
        .with_options(
            t(lang, Key::BotsRunSectionTools),
            t(lang, Key::ReminderFilterAll),
            t(lang, Key::UiLabOptionNone),
            offered.into_iter().map(|r| r.label).collect(),
        )
        .with_review(
            vec![
                (word(&words::ACCOUNT).into(), account.into()),
                (
                    word(&words::DESTINATION).into(),
                    word(&words::PICK_POD).into(),
                ),
            ],
            word(&words::MODE),
            choices,
            selected,
            word(&words::TOOLS),
            word(&words::NONE),
        )
        .with_review_notice(lines.join("\n"))
        .with_option_status(
            disabled,
            t(lang, Key::Back),
            t(lang, Key::BotsReviewSkipToNext),
        )
        .declaring_no_default();
    }
    let (description, action) = match modes {
        MoveModes::Both => (
            "Cloud Light runs chat and Routines without a browser.\nCloud Desktop adds a browser and lets you take control.",
            "Cloud Desktop",
        ),
        MoveModes::Light => (
            "All cloud desktops are in use. Cloud Light runs chat and Routines without a browser.",
            "Cloud Light",
        ),
        MoveModes::Desktop => (
            "Cloud Desktop includes a browser and a desktop you can control.",
            "Cloud Desktop",
        ),
        MoveModes::LocalVm => ("This VM runs on this PC using WSL.", "Run locally"),
    };
    let (title, mut body) = if modes == MoveModes::LocalVm {
        (format!("Run {name} in a local VM?"), description.to_owned())
    } else {
        (
            format!("Move {name} to the cloud?"),
            format!("{description}\n\nKeep this PC online during the preview."),
        )
    };
    if selection.starts_with("s1.") {
        body.push_str(" Routines and results move with your bot. Local files stay here.");
    }
    body.push_str("\nActive Routines can use your subscription even when Koru is closed.");
    if !offered.is_empty() {
        body.push_str("\n\nSelected tools use this PC for chat only. With Full access, they can spend credits and make changes without asking.");
    }
    let dialog = koru_ui::Confirm::asking(title, body, action, "Cancel");
    let dialog = if modes == MoveModes::Both {
        dialog.with_alternative("Cloud Light")
    } else {
        dialog
    };
    dialog
        .with_options(
            "Tools",
            "All",
            "None",
            offered.into_iter().map(|r| r.label).collect(),
        )
        .with_option_status(disabled, "Back", "Next")
        .declaring_no_default()
}

impl MainView {
    pub(in crate::mainview) fn begin_grok_move(
        &mut self,
        tab: u64,
        selected: Result<(Bot, Uuid)>,
        local_vm: bool,
    ) -> bool {
        self.inspect_grok(tab, selected, Action::Route { local_vm })
    }

    pub(in crate::mainview) fn confirm_grok_reply(
        &mut self,
        tab: u64,
        bot: koru_ai_core::bots::BotId,
        profile: Uuid,
        selection: String,
        destination: Option<Uuid>,
    ) -> bool {
        self.recheck_move(tab, bot, profile, selection, false, destination)
    }

    pub(super) fn recheck_move(
        &mut self,
        tab: u64,
        bot: koru_ai_core::bots::BotId,
        profile: Uuid,
        selection: String,
        resumed: bool,
        destination: Option<Uuid>,
    ) -> bool {
        let Some(Ok(saved)) = self
            .asking_bot_tab_mut(tab, bot)
            .and_then(|v| v.cloud_selection())
            .map(|r| r.cloned())
        else {
            self.cloud_watch.stage(bot.as_uuid(), super::Stage::Failed);
            return self.open_cloud_setup(Err(CHANGED));
        };
        if (!resumed && self.tabs().active_tab().id != tab) || saved.id != bot {
            self.cloud_watch.stage(bot.as_uuid(), super::Stage::Failed);
            return self.open_cloud_setup(Err(CHANGED));
        }
        self.inspect_grok(
            tab,
            Ok((saved, profile)),
            Action::Confirmed(selection, resumed, destination),
        )
    }

    pub(super) fn resume_shared(
        &mut self,
        tab: u64,
        bot: Bot,
        profile: Uuid,
        selection: String,
    ) -> bool {
        // A hidden tab's cache is stale by design. Ask the engine to compare
        // the approved snapshot and rebuild the selector from current data.
        if self.asking_bot_tab_mut(tab, bot.id).is_none() {
            self.cloud_watch
                .stage(bot.id.as_uuid(), super::Stage::Failed);
            return self.open_cloud_setup(Err(CHANGED));
        }
        self.inspect_grok(
            tab,
            Ok((bot, profile)),
            Action::Confirmed(selection, true, None),
        )
    }

    fn inspect_grok(&mut self, tab: u64, selected: Result<(Bot, Uuid)>, action: Action) -> bool {
        if self.cloud_check.is_some() {
            return false;
        }
        let (bot, profile) = match selected {
            Ok(v) => v,
            Err(reason) => return self.open_cloud_setup(Err(reason)),
        };
        let (send, result) = mpsc::sync_channel(1);
        #[cfg(not(test))]
        {
            let selected = bot.clone();
            let account = if matches!(action, Action::Route { local_vm: false })
                && self.cloud_watch.routes.account_pod()
            {
                self.cloud_watch
                    .move_accounts
                    .get(&bot.id.as_uuid())
                    .cloned()
            } else {
                None
            };
            let failed = word(&words::PODS_FAILED);
            let wake = self.agent.wake_proxy();
            if std::thread::Builder::new()
                .name("grok-prepare".into())
                .spawn(move || {
                    let _ = send.send(read(&selected, profile).and_then(|selector| {
                        let pods = match account {
                            Some(owner) if !selector.starts_with("r1.") => {
                                load_pods(owner).ok_or(failed)?
                            }
                            _ => Vec::new(),
                        };
                        Ok((selector, pods))
                    }));
                    if let Some(proxy) = wake {
                        let _ = proxy.send_event(koru_workspace_host::app::Wake::Store);
                    }
                })
                .is_err()
            {
                self.cloud_watch
                    .stage(bot.id.as_uuid(), super::Stage::Failed);
                return self.open_cloud_setup(Err(UNAVAILABLE));
            }
        }
        #[cfg(test)]
        drop(send);
        let moving = matches!(action, Action::Confirmed(..));
        let id = bot.id.as_uuid();
        if moving {
            self.cloud_watch.timeline.bots.entry(id).or_default().begin(
                matches!(&action,Action::Confirmed(s,..) if s.starts_with("r1.")),
                Some(bot.main_chat.as_uuid()),
                bot.avatar(),
                &bot.config.name,
            );
        }
        self.cloud_check = Some(Check::Grok(Pending {
            action,
            tab,
            profile,
            selected: Box::new(bot),
            result,
        }));
        if moving {
            self.cloud_watch.stage(id, super::Stage::Inspect);
        }
        true
    }

    pub(super) fn finish_grok_move(&mut self) -> bool {
        let Some(Check::Grok(p)) = &self.cloud_check else {
            return false;
        };
        let result = match p.result.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => Err(UNAVAILABLE),
        };
        let Some(Check::Grok(p)) = self.cloud_check.take() else {
            unreachable!()
        };
        let valid = matches!((&self.pane_context,&self.profile_wait.waiting),
            (Some((_,profile,_,Some(workspace))),None) if profile.as_uuid()==p.profile && workspace.as_uuid()==p.selected.home_workspace.as_uuid())
            && if self.tabs().active_tab().id == p.tab {
                self.asking_bot_tab_mut(p.tab, p.selected.id)
                    .and_then(|v| v.cloud_selection())
                    == Some(Ok(&*p.selected))
            } else {
                matches!(&p.action, Action::Confirmed(selection, ..) if selection.starts_with("s1."))
                    && self.asking_bot_tab_mut(p.tab, p.selected.id).is_some()
            };
        let id = p.selected.id.as_uuid();
        if !valid {
            self.cloud_watch.stage(id, super::Stage::Failed);
            return self.open_cloud_setup(Err(CHANGED));
        }
        let (selection, pods) = match result {
            Ok(selection) => selection,
            Err(CHOOSE_MODEL) if matches!(p.action, Action::Route { .. }) => {
                self.cloud_watch.stage(id, super::Stage::Failed);
                if let Some(view) = self.asking_bot_tab_mut(p.tab, p.selected.id) {
                    view.switch_model();
                }
                return self.open_cloud_setup(Err(CHOOSE_MODEL));
            }
            Err(reason) => {
                self.cloud_watch.stage(id, super::Stage::Failed);
                return self.open_cloud_setup(Err(reason));
            }
        };
        match p.action {
            Action::Route { local_vm } => {
                if self.confirm.is_some() {
                    return self.open_cloud_setup(Err("Finish the open question and try again."));
                }
                if !local_vm
                    && self.offers_pod_plans()
                    && !selection.starts_with("r1.")
                    && (!self.cloud_watch.routes.account_pod() || pods.is_empty())
                {
                    return self.offer_pod_plans(p.selected.id);
                }
                let routes = &self.cloud_watch.routes;
                let bot = p.selected.id.as_uuid();
                if matches!(
                    super::runtime(p.selected.config.model.provider.as_str()),
                    Some("antigravity" | "opencode")
                ) && (local_vm || !routes.account_pod())
                {
                    return self.open_cloud_setup(Err("Choose an account Pod for this provider."));
                }
                let allow_local = !selection.starts_with("s1.")
                    && self.cloud_watch.moves.is_empty()
                    && routes.allows_move(bot, "m1");
                if local_vm
                    && (!allow_local || routes.selected(bot) || !selection.starts_with("m1."))
                {
                    return self.open_cloud_setup(Err(
                        "This bot can’t run in a local VM. Try moving it to the cloud.",
                    ));
                }
                if selection.starts_with("s1.")
                    && (routes.hosted_prefix() != Some("s1") || !self.shared_slot_available(bot))
                {
                    return self.open_cloud_setup(Err(
                        "Moving Routines requires an available cloud computer.",
                    ));
                }
                let selection = if local_vm {
                    selection
                } else if let Some(rest) = selection.strip_prefix("m1.") {
                    if let Some(prefix) = routes.hosted_prefix().filter(|p| {
                        if *p == "s1" {
                            self.shared_slot_available(bot)
                        } else {
                            routes.allows_move(bot, p)
                        }
                    }) {
                        format!("{prefix}.{rest}")
                    } else if allow_local
                        && (routes.selected(bot) || routes.hosted_prefix().is_none())
                    {
                        selection
                    } else {
                        return self.open_cloud_setup(Err(
                            "No cloud computer is available right now. Try again later.",
                        ));
                    }
                } else {
                    selection
                };
                let modes = MoveModes::for_route(
                    &selection,
                    routes.selected(bot),
                    routes.supports_light(),
                    if routes.account_pod() {
                        // Keep both mode cards visible so Desktop can be shown
                        // disabled with a clear explanation while Light remains
                        // selectable on Desktop-full Pods.
                        false
                    } else {
                        routes.desktop_full()
                    },
                );
                let batch = self
                    .cloud_watch
                    .batch
                    .as_ref()
                    .and_then(|b| b.cloud_review(p.selected.id));
                let mut name = p.selected.config.name.clone();
                let mut selection = selection;
                if let Some((count, destination)) = batch {
                    if !selection.starts_with("s1.") || !routes.account_pod() {
                        return self.open_cloud_setup(Err(
                            "Choose an account Pod to move these bots to the cloud.",
                        ));
                    }
                    if let Some((pod, light)) = destination {
                        let chosen = match batch_selection(&selection, &pods, pod, light, modes) {
                            Ok(chosen) => chosen,
                            Err(reason) => return self.open_cloud_setup(Err(reason)),
                        };
                        return self.confirm_grok_reply(
                            p.tab,
                            p.selected.id,
                            p.profile,
                            chosen,
                            Some(pod),
                        );
                    }
                    selection = catalog(&selection).0.to_owned();
                    if count > 1 {
                        name = format!("{count} bots");
                    }
                }
                let mut pod_ids = Vec::new();
                self.toast = None;
                self.confirm = Some((
                    if selection.starts_with("s1.") && routes.account_pod() {
                        if self.move_account().is_none()
                            || self.cloud_watch.move_accounts.get(&bot)
                                != self.move_account().as_ref()
                        {
                            return self.open_cloud_setup(Err(word(&words::UNVERIFIED)));
                        }
                        let workspace = self
                            .pane_context
                            .as_ref()
                            .and_then(|(_, _, rows, current)| {
                                rows.iter().find(|w| Some(w.id) == *current)
                            })
                            .map(|w| w.name.as_str())
                            .unwrap_or("—");
                        let dialog = review_move(
                            &name,
                            &selection,
                            modes,
                            Some((
                                workspace,
                                self.sync_email().unwrap_or_else(|| word(&words::SIGNED_IN)),
                            )),
                        );
                        let dialog = if let Some((count, _)) = batch {
                            dialog.with_review_notice(format!("Koru will move {count} eligible {} from this workspace to this Pod, one at a time. Each bot uses the selected mode and may ask you to sign in. Files and tools from this PC stay on this device.", if count == 1 { "bot" } else { "bots" }))
                        } else {
                            dialog
                        };
                        match destinations(dialog, pods, modes) {
                            Ok((dialog, ids)) => {
                                pod_ids = ids;
                                dialog
                            }
                            Err(reason) => return self.open_cloud_setup(Err(reason)),
                        }
                    } else if !selection.starts_with("r1.") {
                        move_dialog(&p.selected.config.name, &selection, modes)
                    } else {
                        koru_ui::Confirm::asking(
                            "Move local?",
                            "The last VM session did not confirm shutdown. Check for unfinished work before retrying. This restores local routing once the VM is off.",
                            "Move local",
                            "Cancel",
                        )
                    },
                    crate::mainview::trash::ConfirmSubject::SendGrokTest {
                        destinations: pod_ids,
                        tab: p.tab,
                        bot: p.selected.id,
                        profile: p.profile,
                        selection,
                        modes,
                    },
                ));
                true
            }
            Action::Confirmed(expected, resumed, destination)
                if matches_consent(&expected, &selection) && super::is_chat(&expected) =>
            {
                self.start_check(
                    Ok(expected),
                    Some((p.tab, p.selected)),
                    resumed,
                    destination,
                )
            }
            Action::Confirmed(..) => {
                self.cloud_watch.stage(id, super::Stage::Failed);
                self.open_cloud_setup(Err(CHANGED))
            }
        }
    }
}
#[cfg(test)]
mod tests;
