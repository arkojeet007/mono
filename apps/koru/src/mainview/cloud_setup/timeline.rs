// SPDX-License-Identifier: MPL-2.0
//! The sign-in URL and response channel live only in the job. Chat gets
//! display text and a generation which expires on the next transition.
use super::{Check, MainView, SignIn, Stage, Watch};
use koru_ai_ui::bot_move::{Action, Badge, Event, Presentation, Progress};
use koru_draw::icons;
use std::{
    collections::BTreeMap,
    sync::Arc,
    time::{Duration, Instant},
};
use uuid::Uuid;
#[cfg(test)]
mod tests;

#[derive(Default)]
pub(super) struct Moves {
    pub(super) bots: BTreeMap<Uuid, History>,
    tick: Option<Instant>,
    ready_since: Option<Instant>,
}
#[derive(Default)]
pub(super) struct History {
    pub(super) main: Option<Uuid>,
    pub(super) ui: Arc<Presentation>,
    local: bool,
    switch: Option<(&'static str, Badge)>,
    signed: Option<&'static str>,
    pub(super) cancelled: bool,
}

fn event(title: &str, symbol: char) -> Event {
    let now = chrono::Local::now();
    Event {
        at: now.timestamp_millis(),
        time: now.format("%-I:%M %p").to_string(),
        title: title.into(),
        body: String::new(),
        symbol,
        provider: None,
        card: false,
        success: false,
        primary: None,
        expires: None,
    }
}

impl History {
    fn for_chat(&self, chat: Uuid) -> Option<Arc<Presentation>> {
        if self.main == Some(chat) {
            return Some(self.ui.clone());
        }
        // A sibling chat can refresh placement, but the challenge and
        // its actions belong to the main chat alone.
        self.ui.progress.as_ref().map(|progress| {
            Arc::new(Presentation {
                generation: self.ui.generation,
                progress: Some(progress.clone()),
                events: Vec::new(),
            })
        })
    }

    fn edit(&mut self) -> &mut Presentation {
        let ui = Arc::make_mut(&mut self.ui);
        ui.generation = ui.generation.wrapping_add(1);
        ui
    }
    pub(super) fn begin(&mut self, local: bool, main: Option<Uuid>, avatar: u8, name: &str) {
        if self.ui.progress.is_some() {
            return;
        }
        if self.main.is_some() && main.is_some() && self.main != main {
            self.edit().events.clear();
        }
        self.local = local;
        self.switch = None;
        self.main = main.or(self.main);
        self.cancelled = false;
        self.signed = None;
        let ui = self.edit();
        for e in &mut ui.events {
            e.primary = None;
        }
        if ui.events.len() > 60 {
            ui.events.drain(..ui.events.len() - 60);
        }
        ui.events.push(if local {
            event("Move to this device started", icons::DESKTOP)
        } else {
            event("Move to cloud started", icons::CLOUD)
        });
        ui.progress = Some(Progress {
            badge: if local { Badge::Local } else { Badge::Cloud },
            started: Instant::now(),
            avatar,
            name: name.into(),
            label: if local {
                format!("Moving {name} to this device…")
            } else {
                "Checking the conversation and Routines…".into()
            },
        });
    }
    pub(super) fn begin_switch(&mut self, light: bool, main: Uuid, avatar: u8, name: &str) {
        let (mode, badge) = if light {
            ("Light", Badge::DowngradeToLight)
        } else {
            ("Desktop", Badge::UpgradeToDesktop)
        };
        self.begin(false, Some(main), avatar, name);
        self.switch = Some((mode, badge));
        if let Some(start) = self.edit().events.last_mut() {
            start.title = format!("Switching to {mode}");
        }
        self.stage(Stage::WaitingIdle);
    }
    fn label(&mut self, badge: Badge, label: &str) {
        if let Some(p) = self.edit().progress.as_mut() {
            p.badge = badge;
            p.label = label.to_owned();
        }
    }
    pub(super) fn challenge(&mut self, signin: &SignIn, error: Option<&str>) {
        let provider = signin.provider_name();
        self.signed = Some(provider);
        let paste = signin.key_for.is_some()
            || (signin.opened && matches!(provider, "Claude" | "Antigravity"));
        let deepseek = signin.key_for.as_deref() == Some("deepseek");
        let title = if deepseek {
            "DeepSeek API key".to_owned()
        } else if let Some(integration) = &signin.key_for {
            format!("{integration} API key")
        } else if paste {
            format!("Finish signing in to {provider}")
        } else {
            format!("Sign in to {provider}")
        };
        let mut card = event(&title, icons::KEY);
        card.card = true;
        card.provider = Some(signin.profile_key());
        card.body = if signin.device_key_failed {
            "Couldn’t read an active DeepSeek API key from OpenCode on this device. Copy your key and paste it here.".into()
        } else if deepseek {
            "Use your active OpenCode connection from this device or paste a key. The selected Pod will save the key for this bot.".into()
        } else if signin.key_for.is_some() {
            "Copy your API key and paste it here. OpenCode will save it for this bot on the selected Pod.".into()
        } else if paste {
            format!(
                "If {provider} gives you a code, copy it in your browser and paste it here. Otherwise, wait for verification."
            )
        } else if let Some(code) = &signin.device {
            format!("Open the sign-in page and enter {code}. Keep this code private.")
        } else if signin.opened {
            "Finish signing in using your browser. Koru will continue the move.".into()
        } else if provider == "Grok" {
            "Grok uses Cursor for sign-in. Sign in using your browser, then return here.".into()
        } else {
            format!(
                "Connect {provider} on your bot’s cloud computer. Sign in using your browser, then return here."
            )
        };
        if let Some(error) = error {
            card.body.push(' ');
            card.body.push_str(error);
        }
        card.primary = Some(if deepseek && !signin.device_key_failed {
            Action::UseDeepSeek
        } else if signin.key_for.is_some() {
            Action::PasteApiKey
        } else if paste {
            Action::Paste
        } else {
            Action::Browser
        });
        card.expires = Some(signin.deadline);
        self.label(
            Badge::SignIn,
            if signin.key_for.is_some() {
                "Waiting for the API key"
            } else if paste {
                "Waiting for your sign-in code"
            } else {
                "Waiting for sign-in"
            },
        );
        let ui = self.edit();
        if let Some(last) = ui.events.last_mut().filter(|e| e.expires.is_some()) {
            card.at = last.at;
            card.time.clone_from(&last.time);
            *last = card;
        } else {
            ui.events.push(card);
        }
    }
    fn consume(&mut self, cancelled: bool) {
        self.cancelled = cancelled;
        let msg = if cancelled {
            "Canceling move…"
        } else {
            "Verifying sign-in…"
        };
        self.label(Badge::Checking, msg);
        if let Some(e) = self
            .edit()
            .events
            .last_mut()
            .filter(|e| e.expires.is_some())
        {
            e.body.clear();
            e.title = msg.to_owned();
            e.primary = None;
        }
    }
    pub(super) fn stage(&mut self, stage: Stage) {
        self.move_stage(stage, None);
    }
    fn move_stage(&mut self, stage: Stage, selector: Option<&str>) {
        if self.ui.progress.is_none() {
            return;
        }
        if let Some((mode, badge)) = self.switch {
            if stage.running() {
                self.label(badge, stage.text());
            } else {
                self.switch = None;
                let mut result = if stage == Stage::ModeChanged {
                    event(&format!("Switched to {mode}"), icons::CHECK)
                } else {
                    event(&format!("Couldn’t switch to {mode}"), icons::CLOCK)
                };
                result.success = stage == Stage::ModeChanged;
                if !result.success {
                    result.card = true;
                    result.body = if stage == Stage::ModeRestored {
                        stage
                    } else {
                        Stage::ModeFailed
                    }
                    .text()
                    .into();
                }
                let ui = self.edit();
                ui.progress = None;
                ui.events.push(result);
            }
            return;
        }
        if self.cancelled && stage.running() {
            return;
        }
        let stage = if self.cancelled && stage == Stage::SignedIn {
            Stage::Cancelled
        } else {
            stage
        };
        if !stage.running()
            && let Some(provider) = self.signed.take()
        {
            let mut card = if stage == Stage::SignedIn {
                let mut e = event(&format!("Signed in to {provider}"), icons::CHECK);
                e.success = true;
                e
            } else if self.cancelled || stage == Stage::Cancelled {
                event(&format!("{provider} sign-in canceled"), icons::KEY)
            } else {
                let mut e = event(
                    &format!(
                        "{provider} sign-in {}",
                        if stage == Stage::Expired {
                            "expired"
                        } else {
                            "didn’t finish"
                        }
                    ),
                    icons::CLOCK,
                );
                e.body =
                    "Your bot is still on this device. Try again to start a new sign-in.".into();
                e.primary = Some(Action::Retry);
                e
            };
            card.card = true;
            card.provider = Some(match provider {
                "Claude" => "claude",
                "Codex" => "codex",
                _ => "grok",
            });
            let ui = self.edit();
            if let Some(e) = ui.events.last_mut().filter(|e| e.expires.is_some()) {
                *e = card;
            }
            if !matches!(
                stage,
                Stage::SignedIn | Stage::ChatReady | Stage::ChatStopped | Stage::ChatHeld
            ) {
                ui.progress = None;
                return;
            }
        }
        match stage {
            Stage::Inspect
            | Stage::Allocate
            | Stage::ChatStarting
            | Stage::SigningIn
            | Stage::SignedIn => {
                let label = match stage {
                    Stage::Allocate => "Starting the cloud computer…",
                    Stage::ChatStarting => "Starting your bot in the cloud…",
                    _ => stage.text(),
                };
                self.label(Badge::Cloud, label);
            }
            Stage::ChatClosing => {
                self.label(Badge::Checking, "Waiting for this device to take over…")
            }
            _ => {
                let mut e = match stage {
                    Stage::ChatReady | Stage::ChatStopped => {
                        let dest = if stage == Stage::ChatReady {
                            "the cloud"
                        } else {
                            "this device"
                        };
                        let name = &self.ui.progress.as_ref().unwrap().name;
                        let mut e = event(
                            &format!("{name} moved to {dest}"),
                            if stage == Stage::ChatReady {
                                icons::CLOUD
                            } else {
                                icons::DESKTOP
                            },
                        );
                        e.success = true;
                        e
                    }
                    _ => event("Move didn’t finish", icons::CLOCK),
                };
                if !e.success {
                    e.card = true;
                    e.body = if stage == Stage::ModelFailed
                        && let Some(model) = selector
                            .and_then(super::MoveSelection::parse)
                            .filter(|s| Some(s.thread) == self.main)
                            .and_then(|s| s.model_name())
                    {
                        format!(
                            "Your bot stayed on this device. The cloud agent couldn’t use {model}. Choose another model in this chat, then try moving again."
                        )
                    } else {
                        stage.text().into()
                    };
                    if !matches!(stage, Stage::ChatHeld | Stage::Cancelled) {
                        e.primary = Some(Action::Retry);
                    }
                }
                let ui = self.edit();
                ui.progress = None;
                ui.events.push(e);
            }
        }
    }
}

impl Watch {
    pub(super) fn stage(&mut self, id: Uuid, stage: Stage) {
        self.move_stage(id, stage, None)
    }
    pub(super) fn move_stage(&mut self, id: Uuid, stage: Stage, selector: Option<&str>) {
        if let Some(batch) = &mut self.batch {
            batch.receipt(id, stage);
        }
        if let Some(h) = self.timeline.bots.get_mut(&id) {
            h.move_stage(stage, selector)
        }
    }
    pub(in crate::mainview) fn move_deadline(&self) -> Option<Instant> {
        self.timeline.tick
    }
}

impl MainView {
    pub(super) fn record_stage(&mut self, id: Uuid, stage: Stage) {
        if self
            .cloud_watch
            .timeline
            .bots
            .get(&id)
            .is_some_and(|h| h.ui.progress.is_some())
        {
            self.cloud_watch.stage(id, stage)
        } else {
            self.cloud_stage(stage)
        }
    }

    pub(super) fn move_action(&mut self, id: Uuid, generation: u64, action: Action) -> bool {
        let Some(h) = self.cloud_watch.timeline.bots.get_mut(&id) else {
            return false;
        };
        if h.ui.generation != generation {
            return false;
        }
        if matches!(
            action,
            Action::Browser
                | Action::Paste
                | Action::PasteApiKey
                | Action::UseDeepSeek
                | Action::Cancel
                | Action::CopyCode
        ) {
            let Some(current) = h.ui.events.last().filter(|e| e.expires.is_some()) else {
                return false;
            };
            if current.primary.is_none()
                || (action == Action::CopyCode
                    && (current.primary != Some(Action::Browser)
                        || current.provider != Some("codex")))
                || (!matches!(action, Action::Cancel | Action::CopyCode)
                    && current.primary != Some(action)
                    && !(action == Action::PasteApiKey
                        && current.primary == Some(Action::UseDeepSeek)))
            {
                return false;
            }
        }
        if action == Action::Retry {
            if h.ui.progress.is_some() || h.ui.events.last().and_then(|e| e.primary) != Some(action)
            {
                return false;
            }
            let local = h.local;
            if self.chat_connected(id) != local {
                return false;
            }
            return self.choose_bot_roster_action(
                Some(koru_ai_core::bots::BotId::from_uuid(id)),
                self.chat_move_action(id),
            );
        }
        let slot = if let Some(job) = self.cloud_watch.moves.get_mut(&id) {
            &mut job.signin
        } else if let Some(Check::Startup {
            bot: Some(bot),
            signin,
            ..
        }) = &mut self.cloud_check
            && *bot == id
        {
            signin
        } else {
            return false;
        };
        let Some(mut current) = slot.take() else {
            return false;
        };
        if action == Action::Cancel {
            h.consume(true);
            return true;
        }
        if current.deadline <= Instant::now() {
            *slot = Some(current);
            return false;
        }
        let error = match action {
            Action::CopyCode if current.provider == "codex" && current.device.is_some() => {
                let code = current.device.as_deref().unwrap();
                Some(if koru_clipboard::system().set_text(code).is_ok() {
                    "Code copied."
                } else {
                    "Couldn’t copy the code. Enter it manually."
                })
            }
            Action::UseDeepSeek
                if current.provider == "opencode"
                    && current.key_for.as_deref() == Some("deepseek")
                    && !current.device_key_failed =>
            {
                if current
                    .answers
                    .send(super::signin::Answer::UseDeepSeek)
                    .is_ok()
                {
                    h.consume(false);
                    return true;
                }
                Some("Sign-in ended. Try the move again.")
            }
            Action::Paste | Action::PasteApiKey
                if current.key_for.is_some()
                    || (current.opened
                        && matches!(current.provider.as_str(), "claude" | "antigravity")) =>
            {
                if let koru_clipboard::TextPayload::Text(text) = koru_clipboard::system().text()
                    && (super::signin::valid_code(&current.provider, text.trim())
                        || (current.key_for.is_some() && super::signin::valid_api_key(text.trim())))
                    && current
                        .answers
                        .send(super::signin::Answer::Paste(text.trim().to_owned()))
                        .is_ok()
                {
                    h.consume(false);
                    return true;
                }
                Some(if current.key_for.is_some() {
                    "Copy the API key first."
                } else {
                    "Copy the sign-in code from your browser first."
                })
            }
            Action::Browser => {
                if koru_editor::browser::open(&current.url).is_ok() {
                    current.opened = true;
                    None
                } else {
                    Some("Couldn’t open your browser. Try again.")
                }
            }
            _ => {
                *slot = Some(current);
                return false;
            }
        };
        h.challenge(&current, error);
        *slot = Some(current);
        true
    }
}

impl Watch {
    pub(super) fn reconcile_returns(&mut self) {
        for (&id, h) in &mut self.timeline.bots {
            if h.local
                && h.ui
                    .progress
                    .as_ref()
                    .is_some_and(|p| p.badge == Badge::Checking)
                && !self.routes.contains(id)
            {
                h.stage(Stage::ChatStopped);
                if let Some(batch) = &mut self.batch {
                    batch.receipt(id, Stage::ChatStopped);
                }
            }
        }
    }
}
impl MainView {
    pub(in crate::mainview) fn sync_moves(&mut self) -> bool {
        let now = Instant::now();
        let mut changed = false;
        let mut actions = Vec::new();
        let mut controls = Vec::new();
        let mut visible = false;
        let moving = &mut self.cloud_watch.timeline;
        let mut badges = Vec::new();
        for (&id, h) in &moving.bots {
            if let Some(p) = h.ui.progress.as_ref() {
                badges.push((koru_ai_core::bots::BotId::from_uuid(id), p.badge, p.started));
            }
        }
        if !badges.is_empty() && self.explore.showing_bots() {
            visible = true
        }
        for id in self.cloud_watch.routes.ids() {
            if !moving
                .bots
                .get(&id)
                .is_some_and(|h| h.ui.progress.is_some())
                && (self.cloud_watch.routes.reachable(id)
                    || self.cloud_watch.routes.disconnected(id))
            {
                badges.push((
                    koru_ai_core::bots::BotId::from_uuid(id),
                    if self.cloud_watch.routes.reconnecting(id) {
                        Badge::Reconnecting
                    } else if self.cloud_watch.routes.disconnected(id) {
                        Badge::Disconnected
                    } else if self.cloud_watch.routes.can_view(id) {
                        Badge::Desktop
                    } else {
                        Badge::Ready
                    },
                    *moving.ready_since.get_or_insert(now),
                ));
            }
        }
        changed |= self.explore.bots_mut().set_move_badges(badges);
        for (_, group) in self.panes.iter_groups_mut() {
            let active = group.active();
            for (i, tab) in group.iter_tabs_mut().enumerate() {
                let super::super::TabView::Bot(view) = &mut tab.view else {
                    continue;
                };
                let Some(bot) = view.bot() else {
                    continue;
                };
                let id = bot.as_uuid();
                let chat_id = view.chat_id().as_uuid();
                let Some(chat) = view.conversation_mut() else {
                    continue;
                };
                let surface = chat.dictation_surface_mut();
                // Keep a just-cleared queue clear when this tab goes into the
                // background, even before the next Pod inventory refresh.
                if i == active
                    && self
                        .cloud_watch
                        .routes
                        .pod_name(id, &self.account_state)
                        .is_some()
                    && let Some(pending) = surface.bot_reviews_pending(bot)
                {
                    changed |= self.explore.bots_mut().update_cloud_queue(bot, pending);
                }
                let ui = moving.bots.get(&id).and_then(|h| h.for_chat(chat_id));
                if let Some((generation, action)) = surface.take_bot_move_action()
                    && i == active
                    && ui.as_ref().is_some_and(|u| u.generation == generation)
                {
                    actions.push((id, generation, action))
                }
                changed |= surface.set_bot_move(ui);
                let desktop = if i == active {
                    self.cloud_watch
                        .routes
                        .preview(id)
                        .map(|(_, revision)| *revision.as_bytes())
                } else {
                    None
                };
                changed |= surface.set_bot_desktop(desktop);
                if surface.take_bot_control() && i == active && desktop.is_some() {
                    controls.push(id);
                }
                visible |= i == active && surface.bot_move_locked();
            }
        }
        if !visible {
            moving.tick = None
        } else if moving.tick.is_none_or(|due| due <= now) {
            let static_badges = moving.bots.values().all(|h| {
                h.ui.progress
                    .as_ref()
                    .is_none_or(|p| p.badge == Badge::SignIn)
            });
            moving.tick = Some(
                now + Duration::from_millis(if self.reduced_motion || static_badges {
                    1000
                } else {
                    50
                }),
            );
            changed = true;
        }
        for id in controls {
            changed |= self.choose_bot_roster_action(
                Some(koru_ai_core::bots::BotId::from_uuid(id)),
                super::super::MenuAction::ControlCloud,
            );
        }
        for (id, generation, action) in actions {
            if self.move_action(id, generation, action) {
                self.cloud_watch.timeline.tick = Some(Instant::now());
                changed = true;
            }
        }
        changed
    }
}
