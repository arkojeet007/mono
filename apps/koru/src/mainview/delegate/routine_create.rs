// SPDX-License-Identifier: MPL-2.0
//! The window hosts the Bot's creation form; its tab owns the command/receipt.
use super::*;
use crate::bots::view::routine_modal::form::Host;
use koru_ai_core::bots::BotId;
use koru_api_client::bot_routines as wire;

impl MainView {
    pub(super) fn routine_picker(
        &mut self,
        pointer: (f32, f32),
        act: impl FnOnce(
            &mut koru_ai_ui::agent_catalog::config::picker::ModelPicker<
                '_,
                '_,
                koru_ai_core::AiProviderId,
            >,
        ),
    ) -> bool {
        use koru_ai_ui::agent_catalog::config::picker::{MAX_W, Place};
        use koru_draw::geometry::Rect;
        let Some(modal) = self.delegation.as_mut() else {
            return false;
        };
        let Some(host) = modal.routine_creation.as_mut() else {
            return false;
        };
        let Some(popover) = host.picker.take() else {
            return false;
        };
        let viewport = self.viewport;
        let anchor = host
            .picker_anchor
            .filter(|(size, _)| *size == viewport)
            .map(|(_, r)| r)
            .or_else(|| {
                paint::layout(&mut self.engine, modal, viewport)
                    .into_iter()
                    .find_map(|(hit, r)| (hit == Hit::RunPicker).then_some(r))
            });
        let Some(anchor) = anchor else { return true };
        let place = Place {
            anchor,
            viewport: Rect::new(0., 0., viewport.0, viewport.1),
            width: MAX_W,
        };
        let mut host = modal.routine_creation.take().unwrap();
        host.picker_anchor = Some((viewport, anchor));
        if let Some(view) = self.routine_context_tab_mut(host.tab, host.bot) {
            view.routine_picker_run(&mut host, place, pointer, popover, act);
        }
        self.delegation.as_mut().unwrap().routine_creation = Some(host);
        true
    }

    pub(crate) fn begin_routine_creation(&mut self, bot: BotId, tab: u64) -> bool {
        if self.delegation.is_some() {
            return false;
        }
        let Some(world) = self.routine_world() else {
            return false;
        };
        let Some(view) = self.asking_bot_tab_mut(tab, bot) else {
            return false;
        };
        if !view.can_create_routine() && view.routine_creation.draft().is_none() {
            return false;
        }
        let name = view.label();
        let models = view.routine_run_models();
        let draft = view.routine_creation.draft().cloned();
        let busy = view.routine_creation.busy;
        let importance_check = view.routine_importance_support(bot);
        view.routine_creation.answer = None;
        let mut modal = Delegation::open_with_environment(
            &mut self.engine,
            world,
            self.reminder_environment.locale.clone(),
            self.reminder_environment.resolution.current_zone.as_str(),
        );
        modal.kind = modal::repeat::Kind::Repeat;
        let mut host = Host::new(bot, tab, name, draft.is_some());
        host.importance_check = importance_check;
        host.models = models;
        if let Some(wire::Command::Create {
            run, importance, ..
        }) = &draft
        {
            host.importance = *importance;
            host.set_run(run);
        }
        modal.routine_creation = Some(host);
        modal.focus = 0;
        if let Some(wire::Command::Create {
            name,
            objective,
            recurrence,
            ..
        }) = draft
        {
            modal.schedule_name.set_text(&mut self.engine, &name);
            modal.objective.set_text(&mut self.engine, &objective);
            modal.repeat.set_rule(&mut self.engine, &recurrence);
            modal.phase = if busy {
                Phase::Scheduling
            } else {
                Phase::Editing {
                    problem: Some(koru_i18n::Key::BotsRoutineChecking),
                }
            };
        }
        self.delegation = Some(modal);
        self.sync_queue();
        true
    }

    pub(super) fn submit_routine_creation(
        &mut self,
        name: String,
        objective: String,
        recurrence: koru_recurrence::RecurrenceRule,
        run: koru_ai_core::bots::routines::RoutineRun,
    ) -> bool {
        let Some((bot, tab, importance, allowed)) = self
            .delegation
            .as_ref()
            .and_then(|m| m.routine_creation.as_ref())
            .map(|c| {
                (
                    c.bot,
                    c.tab,
                    c.importance,
                    c.uncertain || c.supported || c.importance.is_normal(),
                )
            })
        else {
            return false;
        };
        let Some(view) = self.asking_bot_tab_mut(tab, bot) else {
            self.delegation = None;
            return self.say_asking_tab_gone();
        };
        let answer = if allowed {
            view.create_routine(name, objective, recurrence, run, importance)
        } else {
            Err(koru_i18n::Key::ImportanceRejected)
        };
        if let (Err(words), Some(modal)) = (answer, self.delegation.as_mut()) {
            modal.routine_answered(words);
        }
        true
    }

    pub(super) fn maintain_routine_creation(&mut self) -> bool {
        let Some((bot, tab, saving)) = self.delegation.as_ref().and_then(|m| {
            m.routine_creation
                .as_ref()
                .map(|c| (c.bot, c.tab, matches!(m.phase, Phase::Scheduling)))
        }) else {
            return false;
        };
        let Some(view) = self.asking_bot_tab_mut(tab, bot) else {
            self.delegation = None;
            return self.say_asking_tab_gone();
        };
        if !saving {
            return false;
        }
        let answer = view.routine_creation.answer.take();
        let uncertain = view.routine_creation.draft().is_some();
        match answer {
            Some(Ok(())) => {
                self.delegation = None;
                true
            }
            Some(Err(words)) => {
                let modal = self.delegation.as_mut().unwrap();
                modal.routine_creation.as_mut().unwrap().uncertain = uncertain;
                modal.routine_answered(words);
                true
            }
            None => false,
        }
    }

    pub(super) fn routine_world(&self) -> Option<world::World> {
        let (_, profile, _, Some(workspace)) = self.pane_context.clone()? else {
            return None;
        };
        Some(world::World {
            workspace: koru_delegate_core::WorkspaceId::from_uuid(workspace.as_uuid()),
            workspace_name: String::new(),
            profile: koru_store_core::ProfileId::from_uuid(profile.as_uuid()),
            agents: vec![],
            scopes: vec![],
            context: vec![],
            attachable: None,
            objective: String::new(),
            pill_anchor: None,
            temporary_base: String::new(),
            base_problem: None,
            dropped_context: false,
            chosen_model: None,
            chosen_agent: None,
            chosen_scope: None,
            grant: false,
        })
    }
}
