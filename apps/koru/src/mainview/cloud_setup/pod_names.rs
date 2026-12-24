// SPDX-License-Identifier: MPL-2.0
//! Display names follow the signed-in account's inventory. Never hold up the
//! placement watcher or its reconnect attempts on a network request.
use super::Routes;
use koru_agent_wire::{AccountState, BotPod};
use std::collections::BTreeMap;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use uuid::Uuid;

type Names = BTreeMap<Uuid, String>;
type ReviewMark = (u64, Option<Uuid>);

#[derive(Default)]
pub(super) struct PodNames {
    owner: Option<(u64, Uuid)>,
    placements: BTreeMap<Uuid, blake3::Hash>,
    names: Names,
    pods: Vec<BotPod>,
    reviews: BTreeMap<Uuid, ReviewMark>,
    reading: Option<mpsc::Receiver<(Uuid, ReviewMark)>>,
    pending: Option<mpsc::Receiver<Option<(Vec<BotPod>, Names)>>>,
    next: Option<Instant>,
}

fn index(pods: Vec<BotPod>) -> Option<(Vec<BotPod>, Names)> {
    let mut names = Names::new();
    for pod in &pods {
        for bot in &pod.bots {
            let id = Uuid::parse_str(bot).ok()?;
            if names.insert(id, pod.name.clone()).is_some() {
                return None;
            }
        }
    }
    Some((pods, names))
}

impl PodNames {
    pub(super) fn refresh(&mut self, routes: &mut Routes, account: &AccountState) {
        let owner = Routes::signed_in_account(account);
        let placements = owner
            .map(|_| routes.account_placements())
            .unwrap_or_default();
        if owner != self.owner {
            // Discard late replies and cached Pods for a previous login or sign-out.
            *self = Self {
                owner,
                placements,
                ..Default::default()
            };
        } else if placements != self.placements {
            // Bot placement changed under the same account: invalidate stale
            // pending replies and re-fetch, while retaining last known Pods so
            // the Cloud Pods UI does not flash empty mid-transition.
            self.placements = placements;
            self.names.retain(|id, _| self.placements.contains_key(id));
            self.reviews.retain(|id, _| self.names.contains_key(id));
            self.pending = None;
            self.next = None;
        }
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => {}
                Ok(Some((pods, names))) => {
                    self.pending = None;
                    self.pods = pods;
                    self.names = names;
                    self.names.retain(|id, _| self.placements.contains_key(id));
                    self.reviews.retain(|id, _| self.names.contains_key(id));
                    #[cfg(not(test))]
                    if self.reading.is_none() && !self.names.is_empty() {
                        self.reading = read_reviews(
                            self.names
                                .keys()
                                .copied()
                                .filter(|&bot| routes.reachable(bot))
                                .collect(),
                        );
                    }
                }
                Ok(None) | Err(mpsc::TryRecvError::Disconnected) => {
                    // Transient network or decode failure: retain last known
                    // Pods and names instead of wiping the UI to 0 Pods.
                    self.pending = None;
                }
            }
        }
        routes.set_pod_names(owner, self.names.clone());
        routes.set_pods(owner, self.pods.clone());
        while let Some(rx) = &self.reading {
            match rx.try_recv() {
                Ok((bot, pending)) if self.names.contains_key(&bot) => {
                    self.reviews.insert(bot, pending);
                }
                Ok(_) => {}
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => self.reading = None,
            }
        }
        routes.pod_reviews.clone_from(&self.reviews);
        if owner.is_none()
            || self.pending.is_some()
            || self.next.is_some_and(|t| Instant::now() < t)
        {
            return;
        }
        self.next = Some(Instant::now() + Duration::from_secs(60));
        #[cfg(not(test))]
        if let Some((scope, id)) = owner {
            let (tx, rx) = mpsc::channel();
            if std::thread::Builder::new()
                .name("bot-pod-names".into())
                .spawn(move || {
                    let _ =
                        tx.send(super::grok::load_pods((scope, id.to_string())).and_then(index));
                })
                .is_ok()
            {
                self.pending = Some(rx);
            }
        }
    }
}

// Closed tabs also need a current dot. Use the same authenticated queue as
// the composer, keeping only the count and first ID without blocking reconnects.
#[cfg(not(test))]
fn read_reviews(bots: Vec<Uuid>) -> Option<mpsc::Receiver<(Uuid, ReviewMark)>> {
    use koru_api_client::bot_routines::{Command, Response};
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("bot-pod-reviews".into())
        .spawn(move || {
            let root =
                koru_workspace_host::cli::root_from_args().or_else(koru_channel::channel_root);
            let Some(client) = crate::bots::link::connect(root.as_deref()) else {
                return;
            };
            for id in bots {
                let cmd = Command::Reviews {
                    bot: koru_ai_core::bots::BotId::from_uuid(id),
                    before: None,
                    routine: None,
                    thread: None,
                };
                if let Ok(Response::Reviews { page }) = client.ai().bot_routine(&cmd)
                    && page.bot == id
                {
                    let mark = (page.count, page.items.first().map(|item| item.occurrence));
                    if tx.send((id, mark)).is_err() {
                        break;
                    }
                }
            }
        })
        .ok()?;
    Some(rx)
}

#[cfg(test)]
mod tests;
