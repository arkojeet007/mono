// SPDX-License-Identifier: MPL-2.0

//! Floating **Agent & Model** picker popover for Koru Projects, hosting the shared
//! agent-configuration control (`koru_ai_ui::agent_catalog::config::picker::ModelPicker`)
//! used by both Chat and Bots.
//!
//! This module owns only Koru Projects's off-thread model-discovery bridge and the
//! translation between `CodeHomeView`'s [`AgentOption`] slice and the control's
//! plain [`Inputs`]; all layout, rail paging, cross-agent search, Effort strip,
//! Fast / 1M-context pills, tooltips, keyboard navigation and F12 element
//! nesting run inside `koru-agent-config-ui`.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc;
use std::time::Instant;

use koru_ai_core::{AGENT_DEFAULT_MODEL, AiProviderId, ReasoningChoice, ReasoningLevel};
use koru_ai_ui::agent_catalog::{
    self, CatalogListing,
    config::picker::{
        Agent, AgentAccounts, Applies, Current, FavoriteModel, FooterOffer, Inputs, Listing, MAX_W,
        ModelPicker, Outcome, Picker, PickerState, Place,
        inputs::{default_model_label, model_label},
    },
};
#[cfg(test)]
use koru_ai_wire::AgentModelView;
use koru_draw::geometry::Rect;
use koru_draw::text::TextEngine;
use koru_draw::{brand, icons, scene};
use koru_i18n::{Key as I18nKey, Lang, t};
use koru_ui::tooltip::Tooltip;
use koru_workspace_host::app::Wake;
use vello::Scene;
use vello::kurbo::Affine;
use winit::event::MouseScrollDelta;
use winit::keyboard::{Key, ModifiersState};
use winit::window::CursorIcon;

use crate::code::agent_option::AgentOption;

/// A concrete `(agent, model, effort, fast)` selection returned when the user
/// picks a model or adjusts Effort / Fast / Context in the shared picker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentModelChoice {
    pub agent_index: usize,
    pub agent_id: String,
    pub model_id: String,
    pub model_label: String,
    pub reasoning: ReasoningChoice,
    pub fast: Option<bool>,
}

/// Local API scopes required by Koru Projects's AI gateway calls (matching `koru-ai-ui`).
#[cfg(not(test))]
pub const AI_GATEWAY_SCOPES: &[&str] = &[
    "ai.chat",
    "ai.manage_providers",
    "ai.read_usage",
    "store.read_documents",
    "store.edit_documents",
    "store.manage_workspaces",
];

/// Open a scoped local API client for Koru AI operations (model discovery, chat
/// creation, and initial turn submission). Mirrors `koru_ai_ui::reader::connect_client`.
#[cfg(not(test))]
pub fn connect_ai_gateway_client() -> Result<koru_api_client::Client, koru_store_core::errors::Error>
{
    let root = koru_workspace_host::cli::root_from_args();
    match root.as_deref() {
        Some(r) => koru_api_client::Client::open_at_with_scopes(
            koru_channel::segment(),
            r,
            AI_GATEWAY_SCOPES,
        ),
        None => {
            koru_api_client::Client::ensure_with_scopes(koru_channel::segment(), AI_GATEWAY_SCOPES)
        }
    }
}

#[derive(Clone, Debug)]
#[cfg_attr(test, allow(dead_code))]
enum AgentModelsState {
    Listed(CatalogListing),
    Pending,
    Failed,
}

struct ModelsReply {
    provider: AiProviderId,
    state: AgentModelsState,
}

/// Interactive floating popover for choosing a coding agent, model, effort,
/// Fast mode, and context window — backed by `koru-agent-config-ui`.
pub struct AgentModelPopover {
    open: bool,
    state: Option<PickerState<AiProviderId>>,
    tooltip: Tooltip,
    pointer: (f32, f32),
    place: Place,
    selected_agent: usize,
    listings: HashMap<AiProviderId, AgentModelsState>,
    loading_agents: HashSet<AiProviderId>,
    favorites: Vec<FavoriteModel>,
    open_settings_requested: bool,
    #[cfg_attr(test, allow(dead_code))]
    tx: mpsc::Sender<ModelsReply>,
    rx: mpsc::Receiver<ModelsReply>,
    wake: Option<winit::event_loop::EventLoopProxy<Wake>>,
}

impl Default for AgentModelPopover {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        let zero = Rect::new(0.0, 0.0, 0.0, 0.0);
        Self {
            open: false,
            state: None,
            tooltip: Tooltip::default(),
            pointer: (0.0, 0.0),
            place: Place {
                anchor: zero,
                viewport: zero,
                width: MAX_W,
            },
            selected_agent: 0,
            listings: HashMap::new(),
            loading_agents: HashSet::new(),
            favorites: Vec::new(),
            open_settings_requested: false,
            tx,
            rx,
            wake: None,
        }
    }
}

impl AgentModelPopover {
    pub fn set_wake(&mut self, wake: Option<winit::event_loop::EventLoopProxy<Wake>>) {
        self.wake = wake;
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn take_open_settings_request(&mut self) -> bool {
        std::mem::take(&mut self.open_settings_requested)
    }

    /// Clear stale failed listings whenever an agent's readiness settles to
    /// `Ready`, and prefetch its models immediately if the picker is open.
    pub fn on_agents_updated(&mut self, agents: &[AgentOption]) {
        for agent in agents.iter().filter(|a| a.ready) {
            if let Some(provider) = parse_provider(&agent.id) {
                if matches!(self.listings.get(&provider), Some(AgentModelsState::Failed)) {
                    self.listings.remove(&provider);
                }
                if self.open {
                    self.ensure_models_requested(&provider, false);
                }
            }
        }
    }

    pub fn close(&mut self) {
        self.open = false;
        if let Some(state) = self.state.as_mut() {
            state.release_drag();
            state.reset_placement();
        }
        self.tooltip.clear();
    }

    pub fn release_drag(&mut self) {
        if let Some(state) = self.state.as_mut() {
            state.release_drag();
        }
    }

    pub fn open_for(
        &mut self,
        engine: &mut TextEngine,
        agents: &[AgentOption],
        selected_agent: usize,
    ) {
        self.open = true;
        self.selected_agent = selected_agent.min(agents.len().saturating_sub(1));
        self.favorites = load_favorite_models();
        let _ = self.state.get_or_insert_with(|| PickerState::new(engine));
        // Clear any stale failures so reopening retries previously unavailable agents.
        self.listings
            .retain(|_, state| !matches!(state, AgentModelsState::Failed));
        // Prefetch every ready agent's model list so cross-agent search is ready immediately.
        for agent in agents.iter().filter(|a| a.ready) {
            if let Some(provider) = parse_provider(&agent.id) {
                self.ensure_models_requested(&provider, false);
            }
        }
        let _ = self.run_picker(engine, agents, self.selected_agent, |view| {
            view.reset();
        });
    }

    /// Drain completed off-thread model discovery replies. Returns `true` if redraw needed.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Ok(reply) = self.rx.try_recv() {
            self.loading_agents.remove(&reply.provider);
            if let Some(state) = self.state.as_mut() {
                state.refresh_answered(&reply.provider);
            }
            self.listings.insert(reply.provider, reply.state);
            changed = true;
        }
        changed
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        scene_out: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        anchor: Rect,
        viewport: (f32, f32),
        agents: &[AgentOption],
        selected_agent: usize,
        _selected_model_id: &str,
        _caret_on: bool,
    ) {
        if !self.open || agents.is_empty() {
            return;
        }
        self.selected_agent = selected_agent.min(agents.len().saturating_sub(1));
        self.place = Place {
            anchor,
            viewport: Rect::new(0.0, 0.0, viewport.0, viewport.1),
            width: anchor.w.max(MAX_W).min(MAX_W),
        };
        let _ = self.state.get_or_insert_with(|| PickerState::new(engine));
        let _ = self.run_picker(engine, agents, self.selected_agent, |view| {
            view.draw(scene_out, root);
        });
    }

    pub fn pointer_move(
        &mut self,
        engine: &mut TextEngine,
        agents: &[AgentOption],
        selected_agent: usize,
        x: f32,
        y: f32,
    ) -> bool {
        self.pointer = (x, y);
        if !self.open || agents.is_empty() {
            return false;
        }
        self.selected_agent = selected_agent.min(agents.len().saturating_sub(1));
        let now = Instant::now();
        let (res, _) = self.run_picker(engine, agents, self.selected_agent, |view| {
            view.mouse_move(x, y, now)
        });
        res.flatten().unwrap_or(false)
    }

    /// Returns `(consumed, Option<AgentModelChoice>)`.
    pub fn pointer_press(
        &mut self,
        engine: &mut TextEngine,
        agents: &[AgentOption],
        selected_agent: usize,
        x: f32,
        y: f32,
    ) -> (bool, Option<AgentModelChoice>) {
        self.pointer = (x, y);
        if !self.open || agents.is_empty() {
            return (false, None);
        }
        self.selected_agent = selected_agent.min(agents.len().saturating_sub(1));
        let (res, choice) = self.run_picker(engine, agents, self.selected_agent, |view| {
            view.mouse_down(x, y)
        });
        (res.flatten().is_some(), choice)
    }

    pub fn scroll_by(
        &mut self,
        engine: &mut TextEngine,
        agents: &[AgentOption],
        selected_agent: usize,
        delta: MouseScrollDelta,
    ) -> bool {
        if !self.open || agents.is_empty() {
            return false;
        }
        self.selected_agent = selected_agent.min(agents.len().saturating_sub(1));
        let dy = match delta {
            MouseScrollDelta::LineDelta(_, y) => y,
            MouseScrollDelta::PixelDelta(p) => (p.y as f32) / 30.0,
        };
        let (res, _) = self.run_picker(engine, agents, self.selected_agent, |view| view.scroll(dy));
        res.unwrap_or(false)
    }

    pub fn key(
        &mut self,
        engine: &mut TextEngine,
        agents: &[AgentOption],
        selected_agent: usize,
        key: &Key,
        text: Option<&str>,
        mods: ModifiersState,
    ) -> (bool, Option<AgentModelChoice>) {
        if !self.open || agents.is_empty() {
            return (false, None);
        }
        self.selected_agent = selected_agent.min(agents.len().saturating_sub(1));
        let (res, choice) = self.run_picker(engine, agents, self.selected_agent, |view| {
            view.key(key, text, mods)
        });
        (res.flatten().is_some(), choice)
    }

    pub fn cursor_icon(&self, agents: &[AgentOption], selected_agent: usize) -> Option<CursorIcon> {
        if !self.open || agents.is_empty() {
            return None;
        }
        let state = self.state.as_ref()?;
        let idx = selected_agent.min(agents.len().saturating_sub(1));
        let lang = crate::format::lang();
        let current_provider = parse_provider(&agents[idx].id)?;
        let current_opt = &agents[idx];
        let accounts = build_agent_accounts(agents, self.open);
        let inputs = build_inputs(
            lang,
            agents,
            &self.listings,
            &current_provider,
            current_opt,
            &self.favorites,
            accounts,
            self.place,
        );
        Picker::new(&inputs, state, self.open).cursor(self.pointer.0, self.pointer.1)
    }

    /// Run one operation on the shared [`ModelPicker`], drain and apply all
    /// [`Outcome`]s (updating local shadow state and triggering refreshes), and
    /// resume the picker while it owes a follow-up settlement.
    fn run_picker<R>(
        &mut self,
        engine: &mut TextEngine,
        agents: &[AgentOption],
        selected_agent: usize,
        f: impl FnOnce(&mut ModelPicker<'_, '_, AiProviderId>) -> R,
    ) -> (Option<R>, Option<AgentModelChoice>) {
        if agents.is_empty() {
            return (None, None);
        }
        let mut cur_idx = selected_agent.min(agents.len().saturating_sub(1));
        let mut working: Vec<AgentOption> = agents.to_vec();
        let lang = crate::format::lang();
        let _ = self.state.get_or_insert_with(|| PickerState::new(engine));

        let result = {
            let Some(current_provider) = parse_provider(&working[cur_idx].id) else {
                return (None, None);
            };
            let accounts = build_agent_accounts(&working, self.open);
            let inputs = build_inputs(
                lang,
                &working,
                &self.listings,
                &current_provider,
                &working[cur_idx],
                &self.favorites,
                accounts,
                self.place,
            );
            let state = self.state.as_mut().expect("picker state initialized");
            let mut view = ModelPicker::new(
                &inputs,
                state,
                &mut self.open,
                &mut self.tooltip,
                engine,
                self.pointer,
            );
            f(&mut view)
        };

        let mut emitted: Option<AgentModelChoice> = None;
        loop {
            let outcomes = self
                .state
                .as_mut()
                .map(PickerState::take_outcomes)
                .unwrap_or_default();
            for outcome in outcomes {
                match outcome {
                    Outcome::Model { provider, model } => {
                        if let Some(next_idx) =
                            working.iter().position(|a| a.id == provider.as_str())
                        {
                            let agent_changed = next_idx != cur_idx;
                            cur_idx = next_idx;
                            self.selected_agent = cur_idx;
                            if agent_changed {
                                working[cur_idx].reasoning = ReasoningChoice::Default;
                                working[cur_idx].fast = None;
                            }
                            let offers_fast = self
                                .listings
                                .get(&provider)
                                .and_then(|s| match s {
                                    AgentModelsState::Listed(cat) => cat.find(&model),
                                    _ => None,
                                })
                                .is_some_and(|(listed, _)| listed.fast.is_some());
                            if !offers_fast {
                                working[cur_idx].fast = None;
                            }
                            working[cur_idx].model = model.clone();
                            let label = self.resolve_model_label(&provider, &model, lang);
                            emitted = Some(AgentModelChoice {
                                agent_index: cur_idx,
                                agent_id: working[cur_idx].id.clone(),
                                model_id: model,
                                model_label: label,
                                reasoning: working[cur_idx].reasoning,
                                fast: working[cur_idx].fast,
                            });
                        }
                    }
                    Outcome::Level(effort) => {
                        let reasoning = agent_catalog::reasoning(effort);
                        working[cur_idx].reasoning = reasoning;
                        if let Some(provider) = parse_provider(&working[cur_idx].id) {
                            let label =
                                self.resolve_model_label(&provider, &working[cur_idx].model, lang);
                            emitted = Some(AgentModelChoice {
                                agent_index: cur_idx,
                                agent_id: working[cur_idx].id.clone(),
                                model_id: working[cur_idx].model.clone(),
                                model_label: label,
                                reasoning,
                                fast: working[cur_idx].fast,
                            });
                        }
                    }
                    Outcome::Fast(on) => {
                        working[cur_idx].fast = Some(on);
                        if let Some(provider) = parse_provider(&working[cur_idx].id) {
                            let label =
                                self.resolve_model_label(&provider, &working[cur_idx].model, lang);
                            emitted = Some(AgentModelChoice {
                                agent_index: cur_idx,
                                agent_id: working[cur_idx].id.clone(),
                                model_id: working[cur_idx].model.clone(),
                                model_label: label,
                                reasoning: working[cur_idx].reasoning,
                                fast: Some(on),
                            });
                        }
                    }
                    Outcome::Context(long) => {
                        if let Some(provider) = parse_provider(&working[cur_idx].id)
                            && let Some(AgentModelsState::Listed(cat)) =
                                self.listings.get(&provider)
                            && let Some((listed, _)) = cat.find(&working[cur_idx].model)
                        {
                            let next_id = if long {
                                listed
                                    .context
                                    .as_ref()
                                    .map(|(id, _)| id.clone())
                                    .unwrap_or_else(|| listed.id.clone())
                            } else {
                                listed.id.clone()
                            };
                            working[cur_idx].model = next_id.clone();
                            let label = self.resolve_model_label(&provider, &next_id, lang);
                            emitted = Some(AgentModelChoice {
                                agent_index: cur_idx,
                                agent_id: working[cur_idx].id.clone(),
                                model_id: next_id,
                                model_label: label,
                                reasoning: working[cur_idx].reasoning,
                                fast: working[cur_idx].fast,
                            });
                        }
                    }
                    Outcome::Catalog(provider) => {
                        self.ensure_models_requested(&provider, false);
                    }
                    Outcome::Refresh(provider) => {
                        if let Some(state) = self.state.as_mut() {
                            state.refresh_started(provider.clone());
                        }
                        self.ensure_models_requested(&provider, true);
                    }
                    Outcome::Favorites(next) => {
                        self.favorites = next;
                        save_favorite_models(&self.favorites);
                    }
                    Outcome::Account { provider, account } => {
                        #[cfg(not(test))]
                        if let Some(kind) = koru_ai_ui::agent_key(&provider) {
                            let _ = crate::agent_accounts::use_account(kind, account.as_deref());
                        }
                        #[cfg(test)]
                        let _ = (provider, account);
                    }
                    Outcome::Setup => {
                        self.open_settings_requested = true;
                    }
                    Outcome::BuiltinModel(_)
                    | Outcome::EffortLocked
                    | Outcome::AddAccount(_)
                    | Outcome::SignIn(_)
                    | Outcome::Compact
                    | Outcome::Switch
                    | Outcome::SwitchNote(_)
                    | Outcome::RailAgent(_) => {}
                }
            }

            let pending = self.state.as_ref().is_some_and(PickerState::pending);
            if !pending {
                break;
            }
            let Some(current_provider) = parse_provider(&working[cur_idx].id) else {
                break;
            };
            let accounts = build_agent_accounts(&working, self.open);
            let inputs = build_inputs(
                lang,
                &working,
                &self.listings,
                &current_provider,
                &working[cur_idx],
                &self.favorites,
                accounts,
                self.place,
            );
            let state = self.state.as_mut().expect("picker state initialized");
            ModelPicker::new(
                &inputs,
                state,
                &mut self.open,
                &mut self.tooltip,
                engine,
                self.pointer,
            )
            .resume();
        }

        (Some(result), emitted)
    }

    fn resolve_model_label(&self, provider: &AiProviderId, model_id: &str, lang: Lang) -> String {
        if let Some(AgentModelsState::Listed(cat)) = self.listings.get(provider) {
            let records = cat.records();
            if model_id == AGENT_DEFAULT_MODEL || model_id == "default" {
                return default_model_label(&records, lang);
            }
            if let Some((listed, _)) = cat.find(model_id) {
                return model_label(&koru_ai_ui::agent_catalog::config::picker::ModelRecord {
                    id: &listed.id,
                    group: &listed.group,
                    name: listed.name.as_deref(),
                    description: listed.description.as_deref(),
                    group_name: listed.group_name.as_deref(),
                    legacy: listed.legacy,
                    context: listed.context.as_ref().map(|(id, _)| id.as_str()),
                });
            }
        }
        if model_id == AGENT_DEFAULT_MODEL || model_id == "default" {
            t(lang, I18nKey::AiModelAgentDefault).to_owned()
        } else {
            model_id.to_owned()
        }
    }

    fn ensure_models_requested(&mut self, provider: &AiProviderId, force_refresh: bool) {
        #[cfg(test)]
        {
            let _ = (provider, force_refresh);
            return;
        }
        #[cfg(not(test))]
        {
            if !force_refresh
                && matches!(
                    self.listings.get(provider),
                    Some(AgentModelsState::Listed(_) | AgentModelsState::Pending)
                )
            {
                return;
            }
            if !self.loading_agents.insert(provider.clone()) {
                return;
            }
            self.listings
                .insert(provider.clone(), AgentModelsState::Pending);
            let tx = self.tx.clone();
            let wake = self.wake.clone();
            let provider_owned = provider.clone();
            std::thread::Builder::new()
                .name("koru-code-agent-models".into())
                .spawn(move || {
                    let state = match connect_ai_gateway_client() {
                        Ok(client) => {
                            let mut asks = 0;
                            loop {
                                asks += 1;
                                let res = if force_refresh && asks == 1 {
                                    client.ai().refresh_agent_models(&provider_owned)
                                } else {
                                    client.ai().discover_agent_models(&provider_owned)
                                };
                                match res {
                                    Ok(resp) => {
                                        break AgentModelsState::Listed(
                                            agent_catalog::listing_from(&resp),
                                        );
                                    }
                                    Err(err)
                                        if agent_catalog::is_still_listing(&err)
                                            && asks < agent_catalog::LISTING_ASKS =>
                                    {
                                        continue;
                                    }
                                    Err(err) => {
                                        tracing::warn!(
                                            target: "koru_code::agent_picker",
                                            agent = %provider_owned,
                                            code = %err.code,
                                            message = %err.message,
                                            "agent model discovery failed"
                                        );
                                        break AgentModelsState::Failed;
                                    }
                                }
                            }
                        }
                        Err(err) => {
                            tracing::warn!(
                                target: "koru_code::agent_picker",
                                agent = %provider_owned,
                                %err,
                                "could not connect AI gateway for model discovery"
                            );
                            AgentModelsState::Failed
                        }
                    };
                    let _ = tx.send(ModelsReply {
                        provider: provider_owned,
                        state,
                    });
                    if let Some(proxy) = wake {
                        let _ = proxy.send_event(Wake::Session);
                    }
                })
                .ok();
        }
    }

    #[cfg(test)]
    pub fn set_models_for_test(&mut self, agent_id: &str, models: Vec<AgentModelView>) {
        if let Some(provider) = parse_provider(agent_id) {
            let resp = koru_ai_wire::AgentModelsResponse {
                provider: provider.clone(),
                models,
                modes: Vec::new(),
                default_mode: None,
                levels_per_turn: true,
                models_per_turn: true,
            };
            self.listings.insert(
                provider,
                AgentModelsState::Listed(agent_catalog::listing_from(&resp)),
            );
        }
    }

    #[cfg(test)]
    pub fn geometry_for_test(
        &self,
        agents: &[AgentOption],
        selected_agent: usize,
    ) -> Option<koru_ai_ui::agent_catalog::config::picker::Geometry> {
        let state = self.state.as_ref()?;
        let idx = selected_agent.min(agents.len().saturating_sub(1));
        let provider = parse_provider(&agents[idx].id)?;
        let inputs = build_inputs(
            crate::format::lang(),
            agents,
            &self.listings,
            &provider,
            &agents[idx],
            &self.favorites,
            Vec::new(),
            self.place,
        );
        Picker::new(&inputs, state, self.open).geometry()
    }
}

fn parse_provider(id: &str) -> Option<AiProviderId> {
    AiProviderId::parse(id).ok()
}

#[allow(clippy::too_many_arguments)]
fn build_inputs<'a>(
    lang: Lang,
    agents: &'a [AgentOption],
    listings: &'a HashMap<AiProviderId, AgentModelsState>,
    current_provider: &'a AiProviderId,
    current_opt: &'a AgentOption,
    favorites: &'a [FavoriteModel],
    accounts: Vec<AgentAccounts<AiProviderId>>,
    place: Place,
) -> Inputs<'a, AiProviderId> {
    let mut control_agents = Vec::with_capacity(agents.len());
    for a in agents {
        let Some(id) = parse_provider(&a.id) else {
            continue;
        };
        let key = a.id.strip_prefix("agent-").filter(|k| !k.is_empty());
        let mark = agent_catalog::mark(&id);
        let readiness = Some(a.readiness);
        let listing = match listings.get(&id) {
            Some(AgentModelsState::Listed(cat)) => Listing::Listed(cat.records()),
            Some(AgentModelsState::Failed) => Listing::Failed,
            Some(AgentModelsState::Pending) | None => Listing::Loading,
        };
        control_agents.push(Agent {
            id,
            key,
            label: a.label.as_str(),
            mark,
            readiness,
            hidden: false,
            listing,
        });
    }
    let footer = match listings.get(current_provider) {
        Some(AgentModelsState::Listed(cat)) => cat.footer(&current_opt.model, current_opt.fast),
        _ => FooterOffer::default(),
    };
    Inputs {
        lang,
        agents: control_agents,
        builtin: None,
        current: Some(Current {
            provider: current_provider,
            model: current_opt.model.as_str(),
            effort: agent_catalog::effort(current_opt.reasoning),
        }),
        applies: Applies::NextTask,
        allowed: None,
        handoff: false,
        switch: None,
        preferred: Some(current_provider.clone()),
        favorites,
        manage: true,
        footer,
        report: None,
        accounts,
        place,
    }
}

fn build_agent_accounts(
    agents: &[AgentOption],
    picker_open: bool,
) -> Vec<AgentAccounts<AiProviderId>> {
    #[cfg(test)]
    {
        let _ = (agents, picker_open);
        Vec::new()
    }
    #[cfg(not(test))]
    {
        if !crate::agent_accounts::available() {
            return Vec::new();
        }
        let registry = crate::agent_accounts::registry();
        let mut out = Vec::new();
        for a in agents {
            let Some(provider) = parse_provider(&a.id) else {
                continue;
            };
            let Some(kind) =
                koru_ai_ui::agent_key(&provider).filter(|k| crate::agent_accounts::supported(k))
            else {
                continue;
            };
            let active = registry.active.get(kind).map(String::as_str);
            let choices = crate::agent_accounts::picker_choices(kind, active);
            if picker_open {
                for choice in choices.iter().filter(|c| c.usable) {
                    crate::agent_accounts::want_usage(&(kind.to_owned(), choice.id.clone()), false);
                }
            }
            out.push(AgentAccounts {
                agent: provider,
                choices,
            });
        }
        out
    }
}

fn load_favorite_models() -> Vec<FavoriteModel> {
    #[cfg(test)]
    {
        Vec::new()
    }
    #[cfg(not(test))]
    {
        crate::ai_chat_view::favorite_models()
    }
}

fn save_favorite_models(favorites: &[FavoriteModel]) {
    #[cfg(test)]
    {
        let _ = favorites;
    }
    #[cfg(not(test))]
    {
        crate::ai_chat_view::set_favorite_models(favorites.to_vec());
    }
}

/// Draw an agent's vector brand mark (or fallback icon) inside `rect`.
pub fn draw_agent_mark(
    scene_out: &mut Scene,
    root: Affine,
    engine: &mut TextEngine,
    agent_id: &str,
    rect: Rect,
    color: vello::peniko::Color,
) {
    match koru_ai_ui::provider_mark(agent_id) {
        Some(brand::ProfileMark::Brand(icon)) => {
            scene::draw_brand_icon(scene_out, root, rect, color, icon);
        }
        Some(brand::ProfileMark::Glyph(glyph)) => {
            let layout = engine.icon_layout(glyph, rect.h);
            scene::draw_layout(
                scene_out,
                root,
                &layout,
                rect.x + (rect.w - layout.width()) * 0.5,
                rect.y + (rect.h - layout.height()) * 0.5,
                Some(color),
            );
        }
        None => {
            let layout = engine.icon_layout(icons::SPARKLE, rect.h);
            scene::draw_layout(
                scene_out,
                root,
                &layout,
                rect.x + (rect.w - layout.width()) * 0.5,
                rect.y + (rect.h - layout.height()) * 0.5,
                Some(color),
            );
        }
    }
}

/// Human-friendly display name for a coding agent key (e.g. `"opencode"` → `"OpenCode"`).
pub fn friendly_agent_name(key: &str) -> String {
    let trimmed = key.strip_prefix("agent-").unwrap_or(key);
    match trimmed.to_ascii_lowercase().as_str() {
        "claude" => "Claude".to_owned(),
        "codex" => "Codex".to_owned(),
        "opencode" => "OpenCode".to_owned(),
        "gemini" => "Gemini".to_owned(),
        "copilot" => "GitHub Copilot".to_owned(),
        "cursor" => "Cursor".to_owned(),
        "pi" => "Pi".to_owned(),
        other => {
            let mut chars = other.chars();
            match chars.next() {
                Some(c) => c.to_uppercase().collect::<String>() + chars.as_str(),
                None => "Agent".to_owned(),
            }
        }
    }
}

fn effort_word_key(choice: ReasoningChoice) -> I18nKey {
    match choice {
        ReasoningChoice::Default => I18nKey::AiEffortDefault,
        ReasoningChoice::Off => I18nKey::AiEffortOff,
        ReasoningChoice::On => I18nKey::AiEffortOn,
        ReasoningChoice::Level(ReasoningLevel::Minimal) => I18nKey::AiEffortMinimal,
        ReasoningChoice::Level(ReasoningLevel::Low) => I18nKey::AiEffortLow,
        ReasoningChoice::Level(ReasoningLevel::Medium) => I18nKey::AiEffortMedium,
        ReasoningChoice::Level(ReasoningLevel::High) => I18nKey::AiEffortHigh,
        ReasoningChoice::Level(ReasoningLevel::XHigh) => I18nKey::AiEffortXHigh,
        ReasoningChoice::Level(ReasoningLevel::Max) => I18nKey::AiEffortMax,
    }
}

pub(crate) fn effort_short_word(lang: Lang, choice: ReasoningChoice) -> String {
    let key = match choice {
        ReasoningChoice::Level(ReasoningLevel::Minimal) => I18nKey::AiEffortShortMinimal,
        ReasoningChoice::Level(ReasoningLevel::Low) => I18nKey::AiEffortShortLow,
        ReasoningChoice::Level(ReasoningLevel::Medium) => I18nKey::AiEffortShortMedium,
        ReasoningChoice::Level(ReasoningLevel::High) => I18nKey::AiEffortShortHigh,
        ReasoningChoice::Level(ReasoningLevel::XHigh) => I18nKey::AiEffortShortXHigh,
        ReasoningChoice::Level(ReasoningLevel::Max) => I18nKey::AiEffortShortMax,
        other => effort_word_key(other),
    };
    t(lang, key).to_owned()
}
