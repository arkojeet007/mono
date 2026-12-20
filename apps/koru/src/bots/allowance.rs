// SPDX-License-Identifier: MPL-2.0

//! **Allowance exhaustion & missed-routine recovery for Bots**:
//! computes which Bots are blocked on an exhausted agent account, queries
//! their active & missed routines off the UI thread, and dispatches
//! deduplicated catch-up runs (`RunNow`, at most 1 per distinct routine) and
//! optional main-chat handovers (`skip_note: true`, since an exhausted account
//! cannot write a handoff note).

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use koru_ai_core::ChatId;
use koru_ai_core::bots::{BotCommand, BotId, BotResponse, BotRoutineLiveObservation};
use koru_delegate_core::ScheduleId;
use koru_delegate_schedule::ScheduleState;

use super::roster::RosterBot;
use crate::agent_accounts::{self, ExhaustedAccount};

/// Key identifying one exhaustion episode of one account: dismissing a notice
/// is scoped to this key so recovery clears it and a future limit re-shows it.
pub(crate) type EpisodeKey = (String, Option<String>, Option<i64>);

/// One distinct routine that missed at least one scheduled firing and can be
/// caught up with a single `RunNow` call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MissedRoutine {
    pub bot_id: BotId,
    pub schedule_id: ScheduleId,
    pub definition_revision: u32,
}

/// Routine & missed-run counts for one Bot, cached per exhaustion episode.
#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub(crate) struct BotRoutineAllowance {
    pub active_routines: usize,
    pub missed_routines: Vec<MissedRoutine>,
}

/// One exhausted account together with the Bots in the current workspace that
/// run on it and their cached routine/missed-run summary.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ExhaustedGroup {
    pub account: ExhaustedAccount,
    pub episode: EpisodeKey,
    pub bots: Vec<BotId>,
    pub bot_chats: Vec<(BotId, ChatId)>,
    pub active_routines: usize,
    pub missed_routines: Vec<MissedRoutine>,
}

/// Target for handing over a Bot's main chat without a handoff note.
#[derive(Clone, Debug)]
pub(crate) struct HandoverTarget {
    pub bot_id: BotId,
    pub main_chat: ChatId,
    pub from_label: String,
    pub to_label: String,
    pub target_account: Option<String>,
}

#[derive(Default)]
struct Cache {
    /// Per-episode cached routine status for each Bot.
    by_episode: HashMap<EpisodeKey, HashMap<BotId, BotRoutineAllowance>>,
    /// Episodes currently being fetched on a background thread.
    in_flight: HashSet<EpisodeKey>,
}

fn cache() -> &'static Mutex<Cache> {
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(Cache::default()))
}

static GENERATION: AtomicU64 = AtomicU64::new(0);

/// Monotonic counter bumped whenever background routine/missed-run scans finish.
pub(crate) fn generation() -> u64 {
    GENERATION.load(Ordering::Relaxed)
}

fn bump() {
    GENERATION.fetch_add(1, Ordering::Relaxed);
}

/// Clear cached counts for an episode after the user switches away or reruns.
pub(crate) fn clear_episode(episode: &EpisodeKey) {
    if let Ok(mut guard) = cache().lock() {
        guard.by_episode.remove(episode);
        guard.in_flight.remove(episode);
    }
    bump();
}

/// Check whether `bot` is currently pinned to (or inheriting) an exhausted
/// account. Returns its [`ExhaustedAccount`] and cached missed-routine count.
pub(crate) fn bot_exhaustion(
    bot_id: BotId,
    provider: &koru_ai_core::AiProviderId,
) -> Option<(ExhaustedAccount, BotRoutineAllowance)> {
    let kind = agent_accounts::provider_kind(provider)?;
    let holder_id = bot_id.as_uuid().hyphenated().to_string();
    let account_id = agent_accounts::chosen_for(kind, koru_agent_accounts::Holder::Bot(&holder_id));
    let exhausted = agent_accounts::exhausted_account_for(kind, account_id.as_deref())?;
    let episode: EpisodeKey = (
        exhausted.kind.clone(),
        exhausted.account_id.clone(),
        exhausted.resets_at_ms,
    );
    let routines = cache()
        .lock()
        .ok()
        .and_then(|g| g.by_episode.get(&episode)?.get(&bot_id).cloned())
        .unwrap_or_default();
    Some((exhausted, routines))
}

/// Compute the exhausted-account groups affecting active (non-paused) Bots in
/// `bots`, and trigger a one-shot background routine scan for any episode not
/// yet cached.
pub(crate) fn exhausted_groups(bots: &[RosterBot]) -> Vec<ExhaustedGroup> {
    if !agent_accounts::available() || bots.is_empty() {
        return Vec::new();
    }
    let mut order: Vec<EpisodeKey> = Vec::new();
    let mut groups: HashMap<EpisodeKey, ExhaustedGroup> = HashMap::new();
    for bot in bots {
        if bot.paused || bot.archived {
            continue;
        }
        let Some(kind) = agent_accounts::provider_kind(&bot.provider) else {
            continue;
        };
        let holder_id = bot.id.as_uuid().hyphenated().to_string();
        let account_id =
            agent_accounts::chosen_for(kind, koru_agent_accounts::Holder::Bot(&holder_id));
        // Keep usage warm (throttled to 5 min internally by `USAGE_FLOOR`).
        agent_accounts::want_usage(&(kind.to_owned(), account_id.clone()), false);
        let Some(exhausted) = agent_accounts::exhausted_account_for(kind, account_id.as_deref())
        else {
            continue;
        };
        let episode: EpisodeKey = (
            exhausted.kind.clone(),
            exhausted.account_id.clone(),
            exhausted.resets_at_ms,
        );
        let entry = groups.entry(episode.clone()).or_insert_with(|| {
            order.push(episode.clone());
            ExhaustedGroup {
                account: exhausted,
                episode: episode.clone(),
                bots: Vec::new(),
                bot_chats: Vec::new(),
                active_routines: 0,
                missed_routines: Vec::new(),
            }
        });
        entry.bots.push(bot.id);
        entry.bot_chats.push((bot.id, bot.main_chat));
    }
    if order.is_empty() {
        return Vec::new();
    }

    let mut to_fetch: Vec<(EpisodeKey, Vec<BotId>)> = Vec::new();
    if let Ok(mut guard) = cache().lock() {
        for episode in &order {
            let Some(group) = groups.get_mut(episode) else {
                continue;
            };
            if let Some(by_bot) = guard.by_episode.get(episode) {
                let mut seen: HashSet<(BotId, ScheduleId)> = HashSet::new();
                for bot_id in &group.bots {
                    if let Some(info) = by_bot.get(bot_id) {
                        group.active_routines += info.active_routines;
                        for missed in &info.missed_routines {
                            if seen.insert((missed.bot_id, missed.schedule_id)) {
                                group.missed_routines.push(missed.clone());
                            }
                        }
                    }
                }
            } else if !guard.in_flight.contains(episode) {
                guard.in_flight.insert(episode.clone());
                to_fetch.push((episode.clone(), group.bots.clone()));
            }
        }
    }

    for (episode, bot_ids) in to_fetch {
        spawn_routine_scan(episode, bot_ids);
    }

    order
        .into_iter()
        .filter_map(|ep| groups.remove(&ep))
        .collect()
}

/// Trigger a routine scan for a single Bot when its chat tab is open and its
/// account is exhausted (in case the Bots sidebar is closed).
pub(crate) fn ensure_bot_scanned(bot_id: BotId, episode: EpisodeKey) {
    let should_fetch = cache().lock().is_ok_and(|mut guard| {
        if guard
            .by_episode
            .get(&episode)
            .is_some_and(|m| m.contains_key(&bot_id))
            || guard.in_flight.contains(&episode)
        {
            return false;
        }
        guard.in_flight.insert(episode.clone());
        true
    });
    if should_fetch {
        spawn_routine_scan(episode, vec![bot_id]);
    }
}

fn connect_client() -> Option<koru_api_client::Client> {
    if cfg!(test) {
        return None;
    }
    let root = koru_workspace_host::cli::root_from_args().or_else(koru_channel::channel_root);
    super::link::connect(root.as_deref())
}

fn spawn_routine_scan(episode: EpisodeKey, bot_ids: Vec<BotId>) {
    if cfg!(test) {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("koru-bots-allowance-scan".into())
        .spawn(move || {
            let mut results: HashMap<BotId, BotRoutineAllowance> = HashMap::new();
            if let Some(client) = connect_client() {
                for bot_id in bot_ids {
                    let info = scan_bot_routines(&client, bot_id);
                    results.insert(bot_id, info);
                }
            }
            if let Ok(mut guard) = cache().lock() {
                guard.in_flight.remove(&episode);
                guard.by_episode.entry(episode).or_default().extend(results);
            }
            bump();
        });
}

fn scan_bot_routines(client: &koru_api_client::Client, bot_id: BotId) -> BotRoutineAllowance {
    let mut info = BotRoutineAllowance::default();
    let mut after = None;
    let mut seen = HashSet::new();
    for _ in 0..8 {
        let Ok(BotResponse::Routines { page }) = client.ai().bots(&BotCommand::ReadRoutines {
            bot_id,
            after_schedule: after,
            limit: 16,
        }) else {
            break;
        };
        for item in page.items {
            let BotRoutineLiveObservation::Current {
                definition_revision,
                state: ScheduleState::Active { .. },
                ..
            } = item.live
            else {
                continue;
            };
            info.active_routines += 1;
            if !seen.insert(item.schedule_id) {
                continue;
            }
            if let Ok(koru_api_client::bot_routines::Response::History { snapshot }) = client
                .ai()
                .bot_routine(&koru_api_client::bot_routines::Command::History {
                    bot: bot_id,
                    routine: item.schedule_id.as_uuid(),
                    before: None,
                })
            {
                // A routine counts as having missed runs if its most recent
                // occurrence(s) before any answered run include a "missed"
                // state. Each distinct routine is added at most once.
                let has_recent_missed = snapshot
                    .occurrences
                    .iter()
                    .take_while(|occ| occ.state != "answered")
                    .any(|occ| occ.state == "missed");
                if has_recent_missed {
                    info.missed_routines.push(MissedRoutine {
                        bot_id,
                        schedule_id: item.schedule_id,
                        definition_revision,
                    });
                }
            }
        }
        after = page.next_schedule;
        if after.is_none() {
            break;
        }
    }
    info
}

/// Trigger **at most 1** catch-up `RunNow` per distinct `(bot_id, schedule_id)`
/// on a background thread.
pub(crate) fn rerun_missed_routines(targets: Vec<MissedRoutine>) {
    if cfg!(test) || targets.is_empty() {
        return;
    }
    let mut deduped = Vec::new();
    let mut seen = HashSet::new();
    for target in targets {
        if seen.insert((target.bot_id, target.schedule_id)) {
            deduped.push(target);
        }
    }
    let _ = std::thread::Builder::new()
        .name("koru-bots-rerun-missed".into())
        .spawn(move || {
            let Some(client) = connect_client() else {
                return;
            };
            for target in deduped {
                let cmd = koru_api_client::bot_routines::Command::RunNow {
                    id: uuid::Uuid::new_v4(),
                    bot: target.bot_id,
                    routine: target.schedule_id.as_uuid(),
                    revision: target.definition_revision,
                };
                if let Err(error) = client.ai().bot_routine(&cmd) {
                    tracing::warn!(
                        target: "koru::bots",
                        bot = %target.bot_id,
                        routine = %target.schedule_id,
                        ?error,
                        "missed routine catch-up RunNow failed"
                    );
                }
            }
        });
}

/// Hand over each affected Bot's main chat to the target account with
/// `skip_note: true` (exhausted accounts cannot write a handoff note; Koru
/// hands over using the saved transcript).
pub(crate) fn hand_over_main_chats(targets: Vec<HandoverTarget>) {
    if cfg!(test) || targets.is_empty() {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("koru-bots-allowance-handover".into())
        .spawn(move || {
            let Some(client) = connect_client() else {
                return;
            };
            for target in targets {
                let Ok(koru_ai_wire::bot_threads::Response::Read { snapshot }) = client
                    .ai()
                    .bot_thread(&koru_ai_wire::bot_threads::Command::Read {
                        thread: target.main_chat,
                    })
                else {
                    continue;
                };
                let account = Some(match target.target_account {
                    Some(id) => koru_ai_wire::bot_threads::HandoffAccount::Account { id },
                    None => koru_ai_wire::bot_threads::HandoffAccount::SystemDefault,
                });
                let cmd = koru_ai_wire::bot_threads::Command::Settings {
                    id: uuid::Uuid::new_v4(),
                    bot: target.bot_id,
                    thread: target.main_chat,
                    revision: snapshot.settings_revision,
                    model: snapshot.conversation.chat.current_model,
                    mode: snapshot.conversation.chat.agent_mode,
                    fast: snapshot.conversation.chat.agent_fast,
                    handoff: Some(koru_ai_wire::bot_threads::Handoff {
                        from: target.from_label,
                        to: target.to_label,
                        skip_note: true,
                        account,
                    }),
                };
                if let Err(error) = client.ai().bot_thread(&cmd) {
                    tracing::warn!(
                        target: "koru::bots",
                        bot = %target.bot_id,
                        chat = %target.main_chat,
                        ?error,
                        "allowance switch main-chat handover failed"
                    );
                }
            }
        });
}
