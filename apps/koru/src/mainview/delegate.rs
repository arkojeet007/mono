// SPDX-License-Identifier: MPL-2.0

//! Historical run links, editable re-runs and schedules.
//!
//! ## Why this lives in the container and not in a `koru-delegate-ui` crate
//!
//! The `koru-*-ui` crates exist for surfaces **three apps host** — Settings,
//! the workspace manager, search — and every one of them is chartered to
//! *name no document, no workspace and no session*, with a dependency test in
//! both directions holding it. This surface fails both halves: it names a
//! workspace (D28's grant), documents (the context it pins) and session
//! projects (the working scope), and in M1 it is Koru's alone — the phone has
//! no delegation entry (D15) and neither Koru Terminal nor Koru AI delegates.
//! So it sits beside `reminder_creation` and `link_device`, which is where
//! every other modal this container owns lives. ADR-350 records the choice and
//! what would change it.
//!
//! ## Components
//!
//! - [`world`] — the values the modal is built from, gathered on the window
//!   thread from what this window already holds. **No disk, no store, no
//!   network**, which is what makes opening the surface free.
//! - [`modal`] — the state machine: the four fields, the grant, the focus
//!   ring, and what each control does. Pure.
//! - [`paint`] — one geometry, read by the drawing pass and the hit test.
//! - [`job`] — the only thing that reaches the world: pinning the context and
//!   creating the run, on a worker thread.
//! - [`pills`] — historical run captions and the worker that reads their state.

pub(super) mod job;
pub(crate) mod modal;
pub(crate) mod paint;
pub(super) mod pills;
mod routine_accessibility;
mod routine_create;
pub(super) mod world;

#[cfg(test)]
mod tests;

use koru_core::DocumentId;
use koru_delegate_context::ContextSource;
use koru_delegate_core::RunId;

use super::MainView;
use super::context_menu::{self, ContextMenu, MenuSubject};

pub(crate) use modal::{Delegation, Hit, Outcome, Phase};

impl MainView {
    /// Re-run opens the historical run editor with an editable seed.
    ///
    /// **Nothing here touches disk, the store or the network.** The agents
    /// come from the compiled-in launch catalog and the host's last accepted
    /// readiness snapshot; the projects come from the registry the session
    /// backend already pushed; the workspace and its name come from the pane
    /// context. First use subscribes through the backend worker, and explicit
    /// Retry requests a new probe without waiting in this call.
    pub(crate) fn begin_rerun(&mut self, seed: &koru_runs_ui::ReRun) -> bool {
        if !koru_features::delegate() {
            return false;
        }
        // One outstanding receiver must stay owned until its answer is
        // drained. Replacing the hidden surface is harmless; replacing its
        // `Job` would lose a durable run or schedule's only completion path,
        // including the run pill and index refresh owed after success.
        if self.delegate_job.is_some() {
            return self.show_delegation_in_flight();
        }
        self.ensure_provider_readiness();
        let lang = crate::format::lang();
        let Some((_, profile, workspaces, Some(workspace))) = self.pane_context.clone() else {
            // No workspace, nothing to delegate in or grant. Silent rather
            // than a modal that could only say so.
            return false;
        };
        let workspace_name = workspaces
            .iter()
            .find(|entry| entry.id == workspace)
            .map(|entry| entry.name.clone())
            .unwrap_or_default();
        let store_workspace = koru_delegate_core::WorkspaceId::from_uuid(workspace.as_uuid());

        // An agent turned off on *Agent providers* is not a choice here, and
        // the rest are listed in the person's order.
        let disabled = self.disabled_agents().to_vec();
        let order = self.agent_order();
        let mut profiles: Vec<_> = koru_session_profiles::built_in_profiles()
            .into_iter()
            .filter(|profile| {
                profile
                    .label
                    .agent_key()
                    .is_none_or(|key| !disabled.iter().any(|off| off == key))
            })
            .collect();
        profiles.sort_by_key(|profile| {
            super::agent_providers::order_rank(&order, profile.label.agent_key())
        });
        let agents = world::agents_for(
            &profiles,
            koru_session_profiles::MANAGED_PROVIDER_REGISTRATIONS,
            self.provider_readiness.as_deref(),
            koru_i18n::t(lang, koru_i18n::Key::TerminalPlatformShell),
            koru_i18n::t(lang, koru_i18n::Key::TerminalCustomProfile),
        );
        let temporary_base = self.delegate_temporary_base();
        let scopes = world::scopes_for(
            self.explore.agent_projects(),
            koru_i18n::t(lang, koru_i18n::Key::DelegateScopeTemporary),
            &temporary_base,
        );
        let world = world::World {
            workspace: store_workspace,
            workspace_name,
            profile: koru_store_core::ProfileId::from_uuid(profile.as_uuid()),
            agents,
            scopes,
            context: self.rerun_context(seed),
            attachable: self.open_document_context(store_workspace),
            objective: seed.objective.as_str().to_owned(),
            pill_anchor: None,
            temporary_base,
            base_problem: None,
            dropped_context: seed.dropped,
            chosen_model: seed.requested_model.clone(),
            chosen_agent: Some(seed.agent.clone()),
            chosen_scope: Some(seed.scope.clone()),
            grant: seed.grants.contains(&store_workspace),
        };
        self.delegation = Some(Delegation::open_with_environment(
            &mut self.engine,
            world,
            self.reminder_environment.locale.clone(),
            self.reminder_environment.resolution.current_zone.as_str(),
        ));
        self.discover_delegate_models();
        true
    }

    /// Open the ordinary delegation form over one canonical schedule
    /// snapshot. The form receives only values already held by the schedule
    /// index; opening it performs no Store or network work.
    pub(crate) fn begin_schedule_edit(
        &mut self,
        subject: crate::schedule_index::ScheduleSubject,
    ) -> bool {
        if !koru_features::ai() {
            return false;
        }
        if self.delegate_job.is_some() {
            return self.show_delegation_in_flight();
        }
        if Some(subject.owner) != self.this_device
            || matches!(
                subject.state,
                koru_delegate_schedule::ScheduleState::HandoffPending { .. }
                    | koru_delegate_schedule::ScheduleState::Retired
            )
        {
            return false;
        }
        self.ensure_provider_readiness();
        let lang = crate::format::lang();
        let Some((_, profile, workspaces, Some(workspace))) = self.pane_context.clone() else {
            return false;
        };
        let workspace_id = koru_delegate_core::WorkspaceId::from_uuid(workspace.as_uuid());
        if workspace_id != subject.workspace {
            return false;
        }
        let template = &subject.definition.template;
        let temporary_base = self.delegate_temporary_base();
        let mut scopes = world::scopes_for(
            self.explore.agent_projects(),
            koru_i18n::t(lang, koru_i18n::Key::DelegateScopeTemporary),
            &temporary_base,
        );
        if !scopes.iter().any(|row| row.scope == template.scope) {
            scopes.push(world::ScopeRow {
                scope: template.scope.clone(),
                name: koru_i18n::t(lang, koru_i18n::Key::DelegateScheduleCurrentScope).to_owned(),
                path: None,
                disabled: None,
            });
        }
        let context = template
            .context
            .iter()
            .map(|pointer| self.schedule_context_row(pointer))
            .collect();
        let world = world::World {
            workspace: workspace_id,
            workspace_name: workspaces
                .iter()
                .find(|entry| entry.id == workspace)
                .map(|entry| entry.name.clone())
                .unwrap_or_default(),
            profile: koru_store_core::ProfileId::from_uuid(profile.as_uuid()),
            agents: world::agents_for(
                &koru_session_profiles::built_in_profiles(),
                koru_session_profiles::MANAGED_PROVIDER_REGISTRATIONS,
                self.provider_readiness.as_deref(),
                koru_i18n::t(lang, koru_i18n::Key::TerminalPlatformShell),
                koru_i18n::t(lang, koru_i18n::Key::TerminalCustomProfile),
            ),
            scopes,
            context,
            attachable: self.open_document_context(workspace_id),
            objective: template.objective.as_str().to_owned(),
            pill_anchor: None,
            temporary_base,
            base_problem: None,
            dropped_context: false,
            chosen_model: template.requested_model.clone(),
            chosen_agent: Some(template.agent.clone()),
            chosen_scope: Some(template.scope.clone()),
            grant: template.grants.contains(&workspace_id),
        };
        let seed = modal::EditSeed {
            schedule: subject.schedule,
            expected_revision: subject.definition.revision,
            expected_name: subject.name.clone(),
            requested_by: template.requested_by,
            grants: template.grants.clone(),
        };
        let modal = Delegation::open_edit_with_environment(
            &mut self.engine,
            world,
            self.reminder_environment.locale.clone(),
            self.reminder_environment.resolution.current_zone.as_str(),
            seed,
            &subject.name,
            &subject.definition.recurrence,
        );
        self.delegation = Some(modal);
        self.discover_delegate_models();
        true
    }

    /// **Open the timing dialog of one Bot Routine** (P4.3): the delegation
    /// surface narrowed to the name and the recurrence picker, seeded from
    /// what the Bot's pane last read. Nothing is read or sent to open it.
    pub(crate) fn begin_routine_timing(
        &mut self,
        bot: koru_ai_core::bots::BotId,
        tab: u64,
        seed: crate::bots::routines::control::TimingSeed,
    ) -> bool {
        if self.delegation.is_some() {
            return false;
        }
        let Some(world) = self.routine_world() else {
            return false;
        };
        let lang = crate::format::lang();
        // An answer left by a dialog closed while its Save was out is not
        // this dialog's.
        if let Some(view) = self.routine_context_tab_mut(tab, bot) {
            let _ = view.routines.take_timing_answer();
        }
        let timing = modal::RoutineTiming {
            bot,
            tab,
            schedule: seed.schedule,
            on: seed.on,
            zone: crate::bots::view::context_routines::detail::zone_words(lang, &seed.zone),
        };
        let mut modal = Delegation::open_routine_timing(
            &mut self.engine,
            world,
            self.reminder_environment.locale.clone(),
            self.reminder_environment.resolution.current_zone.as_str(),
            timing,
            &seed.name,
            &seed.recurrence,
        );
        // **Edit is the Routine form, prefilled** (Steven's design,
        // 2026-11-24): name, task and timing together, when the owner said
        // what the Routine does; the timing-only dialog otherwise.
        if let Some(objective) = &seed.objective {
            let name = self
                .routine_context_tab_mut(tab, bot)
                .map(|view| {
                    view.room_panel()
                        .and_then(|r| r.selected_member())
                        .map(|m| m.name.clone())
                        .unwrap_or_else(|| view.label())
                })
                .unwrap_or_default();
            modal.objective.set_text(&mut self.engine, objective);
            let mut host = crate::bots::view::routine_modal::form::Host::new(bot, tab, name, false);
            host.importance_check = self
                .routine_context_tab_mut(tab, bot)
                .and_then(|view| view.routine_importance_support(bot));
            host.avatar = self.routine_context_tab_mut(tab, bot).and_then(|view| {
                view.room_panel()
                    .and_then(|room| room.selected_member())
                    .and_then(|member| member.avatar)
                    .or_else(|| view.tab_face().map(|(face, _)| face))
            });
            host.editing = true;
            if let Some(view) = self
                .routine_context_tab_mut(tab, bot)
                .filter(|v| v.bot() == Some(bot))
            {
                host.models = view.routine_run_models();
            }
            host.set_run(&seed.run);
            host.importance = seed.importance;
            host.save.baseline = seed.importance;
            host.save.saved = Some(crate::bots::view::routine_modal::Fields {
                name: seed.name.clone(),
                recurrence: seed.recurrence.clone(),
                objective: seed.objective.clone(),
                run: Some(seed.run.clone()),
            });
            modal.routine_creation = Some(host);
        }
        self.delegation = Some(modal);
        self.sync_queue();
        true
    }

    /// The open surface's sentences and button labels, for a test.
    #[cfg(test)]
    pub(crate) fn delegation_sentences(&mut self) -> Vec<String> {
        match self.delegation.as_ref() {
            Some(modal) => paint::sentences(&mut self.engine, modal, self.viewport),
            None => Vec::new(),
        }
    }

    /// **The Bot's tab answered the timing dialog's Save.** Applied: the
    /// dialog closes and the pane shows the new timing. Refused: the form
    /// comes back with what was typed and the sentence. Polled from
    /// `maintain`, never from a draw.
    pub(crate) fn maintain_routine_timing(&mut self) -> bool {
        if self.delegation.as_ref().is_some_and(|modal| {
            modal
                .routine_creation
                .as_ref()
                .is_some_and(|host| !host.editing)
        }) {
            return self.maintain_routine_creation();
        }
        use crate::bots::routines::control::TimingAnswer;
        let Some(routine) = self
            .delegation
            .as_ref()
            .and_then(|modal| modal.routine.clone())
        else {
            return false;
        };
        let switching = self
            .delegation
            .as_ref()
            .and_then(|modal| modal.routine_creation.as_ref())
            .is_some_and(|host| host.switching);
        let saving = self
            .delegation
            .as_ref()
            .is_some_and(|modal| matches!(modal.phase, Phase::Scheduling));
        let Some(view) = self.routine_context_tab_mut(routine.tab, routine.bot) else {
            // The tab that asked is gone: nothing can be saved from here.
            self.delegation = None;
            return self.say_asking_tab_gone();
        };
        if switching {
            let data = view.routines.controls_data();
            if data.busy() && !data.native_retry {
                return false;
            }
            let enabled = view.routines.enabled(routine.schedule);
            let problem = data.notes(routine.schedule).first().copied().or_else(|| {
                (data.native_retry || enabled.is_none() || enabled == Some(routine.on))
                    .then_some(koru_i18n::Key::BotsRoutineChecking)
            });
            let modal = self.delegation.as_mut().unwrap();
            modal.routine_creation.as_mut().unwrap().switching = false;
            if let Some(on) = enabled {
                modal.routine.as_mut().unwrap().on = on;
            }
            if let Some(words) = problem {
                modal.routine_answered(words);
            }
            return true;
        }
        let answer = view.routines.take_timing_answer();
        let busy = view.routines.control_busy();
        let level = view.routine_creation.level_answer.take();
        if saving
            && let Some(modal) = self.delegation.as_mut()
            && let Some(host) = modal.routine_creation.as_mut()
        {
            return match host.save.finish(answer, busy, level) {
                None => false,
                Some(Ok(())) => {
                    if let Some(fields) = host.save.next_fields() {
                        let Some(view) = self.routine_context_tab_mut(routine.tab, routine.bot)
                        else {
                            self.delegation = None;
                            return self.say_asking_tab_gone();
                        };
                        if let Err(words) = view.save_routine_timing(
                            routine.schedule,
                            fields.name,
                            fields.recurrence,
                            fields.objective,
                            fields.run,
                        ) && let Some(modal) = self.delegation.as_mut()
                            && let Some(host) = modal.routine_creation.as_mut()
                        {
                            host.save.fields_refused(words);
                            modal.routine_answered(words);
                        }
                        return true;
                    }
                    if host.open_note_after_save {
                        return self.open_editor_instructions();
                    }
                    self.delegation = None;
                    true
                }
                Some(Err(words)) => {
                    modal.routine_answered(words);
                    true
                }
            };
        }
        match answer {
            Some(TimingAnswer::Applied) if saving => {
                self.delegation = None;
                true
            }
            Some(TimingAnswer::Problem(words)) if saving => {
                if let Some(modal) = self.delegation.as_mut() {
                    modal.routine_answered(words);
                }
                true
            }
            // The pane was hidden while the Save was out: its answer is
            // dropped there, so what happened is read again, not claimed.
            None if saving && !busy => {
                if let Some(modal) = self.delegation.as_mut() {
                    modal.routine_answered(koru_i18n::Key::BotsRoutineChecking);
                }
                true
            }
            _ => false,
        }
    }

    fn schedule_context_row(
        &self,
        pointer: &koru_delegate_schedule::ScheduleContextPointer,
    ) -> world::ContextRow {
        let lang = crate::format::lang();
        match pointer {
            koru_delegate_schedule::ScheduleContextPointer::Document {
                workspace,
                document,
            } => world::ContextRow {
                source: ContextSource::Document {
                    workspace: *workspace,
                    document: *document,
                },
                label: self.pinned_label(*document, koru_i18n::Key::RunContextDocument),
                block: false,
            },
            koru_delegate_schedule::ScheduleContextPointer::Block {
                workspace,
                document,
                node,
            } => world::ContextRow {
                source: ContextSource::Block {
                    workspace: *workspace,
                    document: *document,
                    node: *node,
                },
                label: self.pinned_label(*document, koru_i18n::Key::RunContextBlock),
                block: true,
            },
            koru_delegate_schedule::ScheduleContextPointer::Blob {
                workspace,
                blob,
                blob_kind,
            } => world::ContextRow {
                source: ContextSource::Blob {
                    workspace: *workspace,
                    blob: blob.clone(),
                    blob_kind: *blob_kind,
                },
                label: koru_i18n::t(
                    lang,
                    match blob_kind {
                        koru_delegate_core::BlobKind::File => koru_i18n::Key::RunContextFile,
                        koru_delegate_core::BlobKind::Image => koru_i18n::Key::RunContextImage,
                        koru_delegate_core::BlobKind::Pdf => koru_i18n::Key::RunContextPdf,
                    },
                )
                .to_owned(),
                block: false,
            },
        }
    }

    /// Refresh an open draft from the accepted host snapshot, without starting work.
    pub(super) fn update_delegate_readiness(&mut self) -> bool {
        let Some(modal) = self
            .delegation
            .as_mut()
            .filter(|modal| matches!(modal.phase, Phase::Editing { .. }))
        else {
            return false;
        };
        let lang = crate::format::lang();
        let agents = world::agents_for(
            &koru_session_profiles::built_in_profiles(),
            koru_session_profiles::MANAGED_PROVIDER_REGISTRATIONS,
            self.provider_readiness.as_deref(),
            koru_i18n::t(lang, koru_i18n::Key::TerminalPlatformShell),
            koru_i18n::t(lang, koru_i18n::Key::TerminalCustomProfile),
        );
        if modal.world.agents == agents {
            return false;
        }
        modal.replace_agents(agents);
        paint::reveal_focus(&mut self.engine, modal, self.viewport);
        self.discover_delegate_models();
        true
    }

    /// **Where Koru would make a folder for a run that belongs to no
    /// project** (ADR-365), as this window last heard it.
    ///
    /// The chosen folder comes from the settings link, which holds whatever
    /// the authority last confirmed and the registry's default before that.
    /// Turning it into a path is `koru_settings`', spelled once there so the
    /// window and the worker that makes the folder cannot disagree — and it
    /// reads the environment and no disk, which is what lets this be called
    /// while a person is waiting for a surface to open.
    fn delegate_temporary_base(&self) -> String {
        koru_settings::delegate_temporary_base(
            self.delegate_folder
                .authoritative()
                .delegate_temporary_root
                .as_deref(),
        )
        .to_string_lossy()
        .into_owned()
    }

    /// Take whatever the settings worker has, and tell an open surface.
    ///
    /// The section changes for reasons that have nothing to do with this — a
    /// theme, a shortcut — so the row is only rebuilt when the folder it
    /// shows actually moved.
    pub(crate) fn maintain_delegate_folder(&mut self) -> bool {
        let before = self.delegate_temporary_base();
        let agents_before = self.agent_settings_snapshot();
        // What a Settings page draws from this section: the Bots limit, and
        // the switches the page hands here to save.
        let page_reads = |section: &koru_settings::GlobalSettings| {
            (
                section.bots_session_capacity,
                section.start_on_login,
                section.global_dictation_enabled,
                section.global_dictation_shortcut.clone(),
            )
        };
        let capacity_before = page_reads(self.delegate_folder.authoritative());
        if self.delegate_folder.poll().is_none() {
            return false;
        }
        // The same link carries *Agent providers* — the agents turned off
        // and where a new chat starts: what another window changed, or the
        // stored settings arriving at start, reach every surface here.
        let agents_moved = self.agent_settings_snapshot() != agents_before;
        let capacity_moved = page_reads(self.delegate_folder.authoritative()) != capacity_before;
        if agents_moved {
            self.apply_hidden_agents();
        }
        if agents_moved || capacity_moved {
            self.sync_agent_providers();
        }
        let after = self.delegate_temporary_base();
        if after == before {
            return agents_moved || capacity_moved;
        }
        if let Some(modal) = self.delegation.as_mut() {
            modal.chose_temporary_base(Ok(after));
        }
        self.discover_delegate_models();
        true
    }

    /// **A folder was chosen** (ADR-365): remember it, and show it.
    ///
    /// The write goes down the settings link's own worker — nothing here
    /// touches the file — and the surface takes the choice as its answer at
    /// once, because a person is looking at the row they just changed and one
    /// that waited for a round trip would read as a press that did nothing.
    /// The authority's reply then replaces it, so a refusal reconciles.
    pub(crate) fn delegate_folder_chosen(
        &mut self,
        chosen: koru_workspace_host::DelegateFolder,
    ) -> bool {
        let answer = match chosen {
            koru_workspace_host::DelegateFolder::Chosen(folder) => {
                let root = folder.to_string_lossy().into_owned();
                self.delegate_folder.save(
                    koru_settings::GlobalPatch {
                        delegate_temporary_root: koru_settings::Field::Set(root.clone()),
                        ..koru_settings::GlobalPatch::default()
                    },
                    |patch, section| patch.clone().apply(section),
                );
                Ok(root)
            }
            // Nothing is stored and nothing is sent: the row keeps the folder
            // it had, and says why the new one was not taken.
            koru_workspace_host::DelegateFolder::NotWritable => {
                Err(koru_i18n::Key::DelegateScopeBaseRefused)
            }
        };
        match self.delegation.as_mut() {
            Some(modal) => {
                modal.chose_temporary_base(answer);
                self.discover_delegate_models();
                true
            }
            // The surface went while the dialog was up. The setting is still
            // the person's choice and is still remembered; there is simply
            // nothing on screen to redraw.
            None => false,
        }
    }

    /// **What a finished run was given, as rows to hand a new one**
    /// (ADR-366).
    ///
    /// The pins the surface handed over are already filtered: anything whose
    /// source this device can see is in the trash or gone was left out there,
    /// where the state of each pin is known (D48). What is left is turned from
    /// a *pin* -- a document at one version -- back into a *source*, because a
    /// new run pins the material as it stands now rather than inheriting a
    /// version somebody has since moved past. Asking for the same work again
    /// on the same page means the page as it is.
    ///
    /// The label is what this window calls the document, when it happens to
    /// have it open, and otherwise the same words the run's own view uses for
    /// it. A pin carries ids and no title, deliberately, and this surface may
    /// not read the store to find one.
    fn rerun_context(&self, seed: &koru_runs_ui::ReRun) -> Vec<world::ContextRow> {
        let lang = crate::format::lang();
        seed.context
            .iter()
            .map(|item| match item {
                koru_delegate_core::RunContextItem::Document {
                    workspace,
                    document,
                    ..
                } => world::ContextRow {
                    source: ContextSource::Document {
                        workspace: *workspace,
                        document: *document,
                    },
                    label: self.pinned_label(*document, koru_i18n::Key::RunContextDocument),
                    block: false,
                },
                koru_delegate_core::RunContextItem::Block {
                    workspace,
                    document,
                    node,
                    ..
                } => world::ContextRow {
                    source: ContextSource::Block {
                        workspace: *workspace,
                        document: *document,
                        node: *node,
                    },
                    label: self.pinned_label(*document, koru_i18n::Key::RunContextBlock),
                    block: true,
                },
                koru_delegate_core::RunContextItem::Blob {
                    workspace,
                    blob,
                    blob_kind,
                } => world::ContextRow {
                    source: ContextSource::Blob {
                        workspace: *workspace,
                        blob: blob.clone(),
                        blob_kind: *blob_kind,
                    },
                    label: koru_i18n::t(
                        lang,
                        match blob_kind {
                            koru_delegate_core::BlobKind::File => koru_i18n::Key::RunContextFile,
                            koru_delegate_core::BlobKind::Image => koru_i18n::Key::RunContextImage,
                            koru_delegate_core::BlobKind::Pdf => koru_i18n::Key::RunContextPdf,
                        },
                    )
                    .to_owned(),
                    block: false,
                },
            })
            .collect()
    }

    /// What to call a pinned document: the tab showing it, or the word for
    /// what kind of thing it is. Never empty, because a row with no words is a
    /// row that reads as nothing attached.
    fn pinned_label(
        &self,
        document: koru_delegate_core::DocumentId,
        fallback: koru_i18n::Key,
    ) -> String {
        let label = self.document_label(DocumentId::from_uuid(document.as_uuid()));
        match label.is_empty() {
            true => koru_i18n::t(crate::format::lang(), fallback).to_owned(),
            false => label,
        }
    }

    /// The document open in the active tab, as a context row.
    ///
    /// `None` on a tab that is not a document — Welcome, Settings, a session,
    /// the workspace manager — which is the honest answer and the one that
    /// takes the control off the surface rather than dimming it.
    fn open_document_context(
        &self,
        workspace: koru_delegate_core::WorkspaceId,
    ) -> Option<world::ContextRow> {
        let document = self.tabs().active_tab().document.or(self.active_document)?;
        Some(world::ContextRow {
            source: ContextSource::Document {
                workspace,
                document: koru_delegate_core::DocumentId::from_uuid(document.as_uuid()),
            },
            label: self.document_label(document),
            block: false,
        })
    }

    /// What this window calls a document — the label of a tab showing it.
    fn document_label(&self, document: DocumentId) -> String {
        self.panes
            .iter_groups()
            .find_map(|(_, group)| {
                group
                    .tabs()
                    .iter()
                    .find(|tab| tab.document == Some(document))
                    .map(|tab| tab.label.clone())
            })
            .unwrap_or_default()
    }

    pub(crate) fn delegation_open(&self) -> bool {
        self.delegation.is_some()
            || self.assignments.open()
            || self.assignment_slot.artifact_popup()
    }

    /// **The pointer's shape over any modal surface behind `delegation_open`.**
    /// Kept beside `delegation_open` and `delegation_mouse_move` so every
    /// surface that intercepts the pointer also owns its cursor instead of
    /// letting the document underneath answer `CursorIcon::Text`.
    pub(crate) fn delegation_cursor(&self) -> Option<winit::window::CursorIcon> {
        if self.assignment_slot.artifact_popup() {
            return Some(koru_ui::cursor::IDLE);
        }
        if self.assignments.open() {
            return Some(self.assignment_cursor());
        }
        self.delegation.as_ref().map(Delegation::cursor)
    }

    /// Keys, while the surface stands. It is a blocker, so **every** key is
    /// answered here and nothing reaches the document underneath.
    pub(crate) fn delegation_key(
        &mut self,
        key: &winit::keyboard::Key,
        text: Option<&str>,
        mods: winit::keyboard::ModifiersState,
    ) -> bool {
        if self.assignment_slot.artifact_popup() {
            return self.artifact_key(true, key, mods);
        }
        if self.assignments.open() {
            return self.assignment_key(key, text, mods);
        }
        if self.routine_picker(self.pointer, |picker| {
            let _ = picker.key(key, text, mods);
        }) {
            return true;
        }
        let Some(modal) = self.delegation.as_mut() else {
            return false;
        };
        let outcome = modal.key(&mut self.engine, key, text, mods);
        paint::reveal_focus(&mut self.engine, modal, self.viewport);
        self.settle_delegation(outcome);
        true
    }

    pub(crate) fn delegation_scroll(&mut self, delta: f32) -> bool {
        if self.assignment_slot.artifact_popup() {
            return self.artifact_scroll(true, delta);
        }
        if self.assignments.open() {
            return self.assignments.scroll(delta, self.pointer);
        }
        if self.routine_picker(self.pointer, |picker| {
            picker.scroll((delta / 30.).clamp(-4., 4.));
        }) {
            return true;
        }
        let viewport = self.viewport;
        let (x, y) = self.pointer;
        let Some(modal) = self.delegation.as_mut() else {
            return false;
        };
        // **The wheel over the task scrolls the task** (Steven, 2026-11-26:
        // "The scroll is not working"), while it has more than shows; the
        // form scrolls only once it is at an end.
        if let Some(rect) = paint::objective_rect(&mut self.engine, modal, viewport)
            && rect.contains(x, y)
            && modal.objective.overflows(rect)
            && modal.objective.scroll_by(delta)
        {
            return true;
        }
        paint::scroll_by(&mut self.engine, modal, viewport, delta);
        true
    }

    pub(crate) fn delegation_mouse_down(&mut self, x: f32, y: f32) -> bool {
        if self.assignment_slot.artifact_popup() {
            return self.artifact_press(true, x, y);
        }
        if self.assignments.open() {
            return self.assignment_click(x, y);
        }
        if self.routine_picker((x, y), |picker| {
            let _ = picker.mouse_down(x, y);
        }) {
            return true;
        }
        let viewport = self.viewport;
        let Some(modal) = self.delegation.as_mut() else {
            return false;
        };
        if modal
            .routine_creation
            .as_ref()
            .is_some_and(|host| host.priority_open)
        {
            let hit = paint::layout(&mut self.engine, modal, viewport)
                .into_iter()
                .find(|(_, rect)| rect.contains(x, y))
                .map_or(Hit::PriorityPicker, |(hit, _)| hit);
            modal.activate_with_engine(&mut self.engine, hit);
            return true;
        }
        let outside = !paint::panel(&mut self.engine, modal, viewport).contains(x, y);
        let editing = matches!(modal.phase, Phase::Editing { .. });
        if outside && editing {
            // The scrim owns the press: close the draft, but never let the
            // same click activate the document underneath it.
            self.delegation = None;
            return true;
        }
        if outside {
            return true;
        }
        if let Some(geom) = paint::scrollbar(&mut self.engine, modal, viewport)
            && geom.in_gutter(x, y)
        {
            let grab = if geom.on_thumb(x, y) {
                y - geom.thumb_top
            } else {
                geom.thumb_h * 0.5
            };
            modal.scroll = geom.scroll_for_pointer(y, grab);
            modal.scrollbar_drag = Some(grab);
            return true;
        }
        if let Some((_, rect)) = paint::layout(&mut self.engine, modal, viewport)
            .into_iter()
            .find(|(hit, rect)| *hit == Hit::ModelSearch && rect.contains(x, y))
        {
            modal.activate_with_engine(&mut self.engine, Hit::ModelSearch);
            modal.dragging = modal.models.search.click(&mut self.engine, rect, x, y);
            return true;
        }
        if let Some((hit, rect)) = paint::layout(&mut self.engine, modal, viewport)
            .into_iter()
            .find(|(hit, rect)| {
                matches!(
                    hit,
                    Hit::ScheduleName
                        | Hit::ScheduleTime
                        | Hit::ScheduleDay
                        | Hit::ScheduleAdvanced
                        | Hit::ScheduleZone
                ) && rect.contains(x, y)
            })
        {
            modal.activate_with_engine(&mut self.engine, hit);
            if let Some(field) = modal.recurrence_field_mut(hit) {
                let tx = x - rect.x - koru_ui::text_field::PAD + field.scroll();
                field.click(&mut self.engine, tx);
                modal.dragging = true;
            }
            return true;
        }
        if let Some(rect) = paint::objective_rect(&mut self.engine, modal, viewport)
            && rect.contains(x, y)
        {
            // Its scrollbar is pressed and dragged, as a list's is.
            if modal.objective.scrollbar_press(rect, x, y) {
                return true;
            }
            let engine = &mut self.engine;
            modal.dragging = modal.objective.click(engine, rect, x, y);
            modal.activate_with_engine(&mut self.engine, Hit::Objective);
            return true;
        }
        if let Some(hit) = paint::hit_at(&mut self.engine, modal, viewport, x, y) {
            let outcome = modal.activate_with_engine(&mut self.engine, hit);
            paint::reveal_focus(&mut self.engine, modal, viewport);
            self.settle_delegation(outcome);
        }
        true
    }

    pub(crate) fn delegation_mouse_move(&mut self, x: f32, y: f32) -> bool {
        if self.assignment_slot.artifact_popup() {
            return self.artifact_hover(true, x, y);
        }
        if self.assignments.open() {
            return self.assignment_drag(x, y);
        }
        if self.routine_picker((x, y), |picker| {
            let _ = picker.mouse_move(x, y, std::time::Instant::now());
        }) {
            return true;
        }
        let viewport = self.viewport;
        let Some(modal) = self.delegation.as_mut() else {
            return false;
        };
        if let Some(grab) = modal.scrollbar_drag
            && let Some(geom) = paint::scrollbar(&mut self.engine, modal, viewport)
        {
            modal.scroll = geom.scroll_for_pointer(y, grab);
            return true;
        }
        if modal.dragging
            && modal.focused() == Some(Hit::ModelSearch)
            && let Some((_, rect)) = paint::layout(&mut self.engine, modal, viewport)
                .into_iter()
                .find(|(hit, _)| *hit == Hit::ModelSearch)
        {
            modal.models.search.drag(&mut self.engine, rect, x, y);
            return true;
        }
        if modal.dragging
            && let Some(
                hit @ (Hit::ScheduleName
                | Hit::ScheduleTime
                | Hit::ScheduleDay
                | Hit::ScheduleAdvanced
                | Hit::ScheduleZone),
            ) = modal.focused()
            && let Some(rect) = paint::field_rect(&mut self.engine, modal, viewport, hit)
            && let Some(field) = modal.recurrence_field_mut(hit)
        {
            let tx = x - rect.x - koru_ui::text_field::PAD + field.scroll();
            field.drag_to(&mut self.engine, tx);
            return true;
        }
        if let Some(rect) = paint::objective_rect(&mut self.engine, modal, viewport)
            && modal.objective.scrollbar_drag(rect, y)
        {
            return true;
        }
        if modal.dragging
            && let Some(rect) = paint::objective_rect(&mut self.engine, modal, viewport)
        {
            let engine = &mut self.engine;
            modal.objective.drag(engine, rect, x, y);
            return true;
        }
        let hover = paint::hit_at(&mut self.engine, modal, viewport, x, y);
        let changed = modal.hover != hover;
        modal.hover = hover;
        changed
    }

    pub(crate) fn delegation_mouse_up(&mut self) -> bool {
        if self.assignment_slot.artifact_popup() {
            return true;
        }
        if self.assignments.open() {
            return self.assignment_release();
        }
        if let Some(picker) = self
            .delegation
            .as_mut()
            .and_then(|m| m.routine_creation.as_mut())
            .and_then(|h| h.picker.as_mut())
        {
            crate::bots::BotView::release_routine_drag(picker);
            return true;
        }
        let Some(modal) = self.delegation.as_mut() else {
            return false;
        };
        modal.objective.release();
        modal.models.search.release();
        let dragged = modal.scrollbar_drag.take().is_some();
        std::mem::take(&mut modal.dragging) || dragged
    }

    fn settle_delegation(&mut self, outcome: Outcome) -> bool {
        self.discover_delegate_models();
        match outcome {
            Outcome::Keep => true,
            Outcome::Ignored => false,
            Outcome::EditInstructions => self.open_editor_instructions(),
            Outcome::ToggleRoutine => {
                let Some(routine) = self
                    .delegation
                    .as_ref()
                    .and_then(|modal| modal.routine.clone())
                else {
                    return false;
                };
                let Some(view) = self.routine_context_tab_mut(routine.tab, routine.bot) else {
                    return self.say_asking_tab_gone();
                };
                let data = view.routines.controls_data();
                let command = if data.native_retry
                    && data.doing(routine.schedule).is_some_and(|doing| {
                        matches!(
                            doing,
                            crate::bots::routines::control::Doing::Pausing
                                | crate::bots::routines::control::Doing::TurningOn
                        )
                    }) {
                    view.routines.retry_native()
                } else {
                    view.routines.set_enabled(routine.schedule, !routine.on)
                };
                let sent = view.send_routine_control(command);
                let enabled = view.routines.enabled(routine.schedule);
                let modal = self.delegation.as_mut().unwrap();
                if sent {
                    modal.routine_creation.as_mut().unwrap().switching = true;
                    modal.phase = Phase::Editing { problem: None };
                } else if enabled == Some(!routine.on) {
                    modal.routine.as_mut().unwrap().on = !routine.on;
                } else {
                    modal.routine_answered(koru_i18n::Key::BotsRoutineErrPending);
                }
                true
            }
            Outcome::Close => {
                self.delegation = None;
                true
            }
            // **The surface goes first, then the tab.** Opening a run selects
            // a tab and records a jump; leaving a modal up over it would put
            // a scrim over the thing the person just asked to see.
            // `open_run_tab` is the one door — the pill, the navigator and
            // Ctrl+Shift+E all go through it — so this cannot drift into a
            // second way of opening a run.
            Outcome::ViewRun(run) => {
                self.delegation = None;
                self.open_run_tab(run);
                true
            }
            // **A native dialog is not a modal's to open** (ADR-365): it
            // blocks, and this container performs every picker off the press
            // through the shell, which is what `ask_pane` is.
            Outcome::RefreshProvider(kind) => {
                self.refresh_managed_provider(kind);
                true
            }
            Outcome::ChooseFolder => {
                let lang = crate::format::lang();
                let start = self
                    .delegation
                    .as_ref()
                    .map(|modal| std::path::PathBuf::from(&modal.world.temporary_base));
                self.ask_pane(koru_workspace_host::PaneRequest::ChooseDelegateFolder {
                    title: koru_i18n::t(lang, koru_i18n::Key::DelegateFolderPickerTitle).to_owned(),
                    start,
                })
            }
            // **One Save is one command**, sent by the Bot's own tab over its
            // link. The surface stays up, saying *Saving…*, until that tab
            // answers (`maintain_routine_timing`).
            Outcome::CreateRoutine {
                name,
                objective,
                recurrence,
                run,
            } => self.submit_routine_creation(name, objective, recurrence, run),
            Outcome::SaveRoutineTiming {
                schedule,
                name,
                recurrence,
                objective,
                run,
            } => {
                let Some(routine) = self
                    .delegation
                    .as_ref()
                    .and_then(|modal| modal.routine.clone())
                else {
                    return false;
                };
                let (write_fields, choice) = self
                    .delegation
                    .as_mut()
                    .and_then(|m| m.routine_creation.as_mut())
                    .map(|host| {
                        host.save.begin(
                            crate::bots::view::routine_modal::Fields {
                                name: name.clone(),
                                recurrence: recurrence.clone(),
                                objective: objective.clone(),
                                run: run.clone(),
                            },
                            host.importance,
                            host.supported,
                        )
                    })
                    .unwrap_or((true, None));
                let sent = match self.routine_context_tab_mut(routine.tab, routine.bot) {
                    Some(view) => {
                        if let Some(choice) = choice {
                            view.save_importance(routine.bot, schedule.as_uuid(), choice);
                        }
                        if write_fields {
                            view.save_routine_timing(schedule, name, recurrence, objective, run)
                        } else {
                            Ok(())
                        }
                    }
                    None => {
                        self.delegation = None;
                        return self.say_asking_tab_gone();
                    }
                };
                if let (Err(words), Some(modal)) = (sent, self.delegation.as_mut()) {
                    if let Some(host) = modal.routine_creation.as_mut() {
                        host.save.fields_refused(words);
                    } else {
                        modal.routine_answered(words);
                    }
                }
                true
            }
            Outcome::Delegate(request) => {
                // `begin_rerun` keeps this unreachable through the UI,
                // but the ownership invariant belongs at the assignment too:
                // no future route may overwrite a receiver that has not been
                // drained. Retire the impossible second surface and say why.
                if self.delegate_job.is_some() {
                    self.delegation = None;
                    return self.show_delegation_in_flight();
                }
                let correlation = request.correlation();
                // The agent a canvas's new node starts with, when it is still
                // ready (`CanvasRuns::default_agent`).
                if matches!(request.submission, modal::Submission::RunOnce { .. }) {
                    self.canvas_runs.remember_modal_agent(request.agent.clone());
                }
                let client = self.delegate_client.clone();
                let wake = self.agent.wake_proxy();
                match job::start(client, *request, wake) {
                    Ok(started) => self.delegate_job = Some(started),
                    Err(phase) => {
                        if let Some(modal) = self.delegation.as_mut() {
                            modal.answered_for(correlation, phase);
                        }
                    }
                }
                true
            }
        }
    }

    /// Explain why another delegation cannot open while the preceding
    /// request is still awaiting its one durable answer. The worker's own
    /// localized progress wording is accurate for both request kinds and
    /// avoids inventing a second description of the same state.
    fn show_delegation_in_flight(&mut self) -> bool {
        let Some(mode) = self.delegate_job.as_ref().map(|job| job.correlation.mode) else {
            return false;
        };
        let key = match mode {
            modal::repeat::Kind::RunOnce => koru_i18n::Key::DelegateSending,
            modal::repeat::Kind::Repeat => koru_i18n::Key::DelegateScheduleSending,
        };
        let key = self
            .delegate_job
            .as_ref()
            .is_some_and(|job| job.correlation.edit)
            .then_some(koru_i18n::Key::DelegateScheduleSaving)
            .unwrap_or(key);
        self.toast = Some((
            koru_ui::Toast::new(
                koru_i18n::t(crate::format::lang(), key).to_owned(),
                None,
                std::time::Instant::now(),
            ),
            super::ToastPayload::None,
        ));
        true
    }

    /// Drain the worker. Called from `maintain`, never from a draw.
    pub(crate) fn maintain_delegation(&mut self) -> bool {
        let Some(job) = self.delegate_job.as_ref() else {
            return false;
        };
        let Some(answer) = job.try_take() else {
            return false;
        };
        let correlation = job.correlation;
        let anchor = job.pill_anchor;
        let schedule_name = job.schedule_name.clone();
        self.delegate_job = None;
        if answer.correlation != correlation || !correlation.accepts_phase(&answer.phase) {
            return false;
        }
        // **The crumb, on the window thread, the moment the run is real**
        // (D7, D8). The pill is a durable mark in a person's document, so it
        // is left through the document's own editing path — the shell serves
        // the queue in the same sweep it serves task commands — and never from
        // the worker, which holds no document and no workspace.
        //
        // It is queued whether or not the surface that asked is still up: the
        // run exists either way (§7.1), and the crumb is the gesture's promise
        // rather than the modal's.
        // **A run that has just been created is a run the Agents navigator
        // does not know about.** Its list is answered by a worker that only
        // looks when it is asked, so the one moment a new run appears is the
        // moment to ask: nothing else on this device knows a run was made.
        if matches!(&answer.phase, Phase::Done { .. }) {
            self.run_index.refresh();
        }
        if let (Some(anchor), Phase::Done { document, .. }) = (anchor, &answer.phase) {
            self.pending_run_pills
                .push(koru_workspace_host::runpill::RunPill {
                    document: anchor.document,
                    node: anchor.node,
                    run: *document,
                    label: koru_i18n::t(
                        crate::format::lang(),
                        koru_i18n::Key::DelegateRunPillLabel,
                    )
                    .to_owned(),
                });
        }
        if let (Some(anchor), Some(name), Phase::Scheduled { schedule }) =
            (anchor, schedule_name, &answer.phase)
            && !answer.correlation.edit
        {
            self.pending_schedule_pills
                .push(koru_workspace_host::schedulepill::SchedulePill {
                    document: anchor.document,
                    node: anchor.node,
                    schedule: *schedule,
                    label: name.as_str().to_owned(),
                });
            self.schedule_index.refresh();
        }
        let edit_refused =
            answer.correlation.edit && matches!(&answer.phase, Phase::Refused { .. });
        if edit_refused {
            self.schedule_index.refresh();
        }
        let shown = self
            .delegation
            .as_mut()
            .is_some_and(|modal| modal.answered_for(answer.correlation, answer.phase.clone()));
        if shown {
            return true;
        }
        // Somebody closed the modal while the request was out, or replaced it
        // with a surface carrying another exact request. The old answer is
        // still real, but it may only become a toast; it must never mutate the
        // new draft.
        self.toast = Some((
            koru_ui::Toast::new(
                toast_line(&answer.phase, answer.correlation.edit),
                None,
                std::time::Instant::now(),
            ),
            super::ToastPayload::None,
        ));
        true
    }

    pub(crate) fn draw_delegation(
        &mut self,
        canvas: &mut vello::Scene,
        root: vello::kurbo::Affine,
    ) {
        self.draw_assignment(canvas, root);
        self.draw_artifact_popup(canvas, root);
        let viewport = self.viewport;
        if let Some(modal) = self.delegation.as_mut() {
            paint::draw(modal, canvas, root, &mut self.engine, viewport);
        }
        self.routine_picker(self.pointer, |picker| picker.draw(canvas, root));
    }
}

impl MainView {
    fn open_editor_instructions(&mut self) -> bool {
        let Some(modal) = self.delegation.as_ref() else {
            return false;
        };
        let Some(target) = modal.routine.clone() else {
            return false;
        };
        let name = modal.schedule_name.value();
        self.delegation = None;
        self.open_routine_note(
            target.bot,
            crate::bots::routine_note::NoteSource::Instructions(target.schedule),
            &name,
        )
    }
}

/// What a toast says about an answer whose surface has gone.
fn toast_line(phase: &Phase, edit: bool) -> String {
    let lang = crate::format::lang();
    match phase {
        Phase::Done { run, .. } => koru_i18n::fill(
            koru_i18n::t(lang, koru_i18n::Key::DelegateSent),
            &[&run_label(*run)],
        ),
        Phase::Scheduled { .. } if edit => {
            koru_i18n::t(lang, koru_i18n::Key::DelegateScheduleUpdated).to_owned()
        }
        Phase::Scheduled { .. } => {
            koru_i18n::t(lang, koru_i18n::Key::DelegateScheduleCreated).to_owned()
        }
        Phase::Refused { code } => {
            koru_i18n::fill(koru_i18n::t(lang, koru_i18n::Key::DelegateRefused), &[code])
        }
        Phase::Editing { .. } | Phase::Sending | Phase::Scheduling => String::new(),
    }
}

/// **What a run is called where a person reads about it.**
///
/// The two-word name derived from the id (ADR-360), not the id: a UUID is
/// not something anyone recognises, and this is the same label the navigator
/// row, the tab and the pill already carry. Derived rather than looked up, so
/// the window thread reads no store to say it.
///
/// One function for the modal and the toast, because they say the same
/// sentence and only differ in where it is drawn.
pub(crate) fn run_label(run: RunId) -> String {
    koru_delegate_core::RunName::of(run).to_string()
}

impl MainView {
    /// The surface's rectangle, for the dictation indicator to hang from.
    pub(crate) fn delegation_panel(&self) -> Option<koru_draw::geometry::Rect> {
        // The panel is measured, so this needs the engine; `dictation_anchor`
        // reads it from an `&self`. Measuring is pure and cheap, and a cached
        // rectangle would be a second answer to drift, so the anchor is the
        // panel's *outer* bound computed from the last drawn viewport.
        self.delegation
            .as_ref()
            .map(|_| paint::anchor(self.viewport))
    }
}

// ------------------------------------------------------------ the pill's caption

impl MainView {
    /// **Keep every run pill on screen saying the truth** (D8, D16).
    ///
    /// Three steps, all cheap, none of them I/O: gather the runs the open
    /// leaves are drawing pills for, take whatever the worker has answered,
    /// and start the worker again when something on screen is still moving.
    /// The captions themselves ride the entity-title channel every routed
    /// document pill already uses, so a resolved run redraws through exactly
    /// one path.
    pub(crate) fn maintain_run_pills(&mut self, now: std::time::Instant) -> bool {
        let mut wanted: std::collections::HashMap<String, koru_store_core::ids::DocumentId> =
            std::collections::HashMap::new();
        for tab in self.tabs_mut().iter_mut() {
            if let super::TabView::Leaf(leaf) = &mut tab.view {
                for run in leaf.run_pill_documents() {
                    wanted.insert(
                        run.to_storage(),
                        koru_store_core::ids::DocumentId::from_uuid(run.as_uuid()),
                    );
                }
            }
        }
        // **A canvas's agent nodes are read by the same worker**, not a
        // second poller: one read per moving run, whoever is showing it.
        wanted.extend(self.canvas_runs.run_documents());
        self.run_pills_wanted = wanted;

        let mut changed = false;
        if let Some(answers) = self.run_pill_worker.take() {
            for answer in answers {
                let fresh = self.run_pill_states.get(&answer.document) != Some(&answer.state);
                self.run_pill_states
                    .insert(answer.document.clone(), answer.state);
                changed |= fresh;
            }
            if changed {
                changed = self.recompose_run_pill_captions();
            }
        }

        // **The idle case is the common one**, and it asks nothing: a document
        // whose delegations have all finished leaves `unsettled` empty, and a
        // window with no run pill on screen never reaches the worker at all.
        let unsettled = pills::unsettled(&self.run_pills_wanted, &self.run_pill_states);
        if let Some((_, _, _, Some(workspace))) = self.pane_context.clone() {
            let client = self.delegate_client.clone();
            self.run_pill_worker.refresh(
                now,
                client.as_ref(),
                koru_store_core::ids::WorkspaceId::from_uuid(workspace.as_uuid()),
                &unsettled,
                self.agent.wake_proxy(),
            );
        }
        changed
    }

    /// **The menu a right-click on a run pill opens** (ADR-369).
    ///
    /// What the run produced is already in hand: the same header the pill's
    /// caption is projected from carries it, so **nothing here reads the
    /// store or the artifact database**, and the rows are fixed at open the
    /// way every other menu in this window's are. A run that has registered
    /// nothing says so rather than opening an empty panel.
    pub(crate) fn drain_run_pill_menu(&mut self, at: (f32, f32)) -> bool {
        let asked = match &mut self.tabs_mut().active_mut().view {
            super::TabView::Leaf(leaf) => leaf.take_wants_run_menu(),
            _ => None,
        };
        let Some(document) = asked else {
            return false;
        };
        // A run pill is document content and still draws; with Delegate
        // hidden pressing it opens nothing (koru-features).
        if !koru_features::ai() {
            return false;
        }
        self.open_run_pill_menu(document, at)
    }

    pub(crate) fn drain_schedule_pill_menu(&mut self, at: (f32, f32)) -> bool {
        let asked = match &mut self.tabs_mut().active_mut().view {
            super::TabView::Leaf(leaf) => leaf.take_wants_schedule_menu(),
            _ => None,
        };
        let Some(schedule) = asked.and_then(|id| id.parse().ok()) else {
            return false;
        };
        if !koru_features::ai() {
            return false;
        }
        self.open_schedule_menu(vec![schedule], at)
    }

    /// The same menu, over a run this window has already resolved — the half
    /// that builds the rows, so opening one can be driven without a pointer.
    pub(crate) fn open_run_pill_menu(&mut self, document: DocumentId, at: (f32, f32)) -> bool {
        // Titles are drawn and never logged (standing requirement 7).
        let titles: Vec<String> = self
            .run_pill_states
            .get(&document.to_storage())
            .map(|state| {
                state
                    .results
                    .iter()
                    .map(|result| result.title.as_str().to_owned())
                    .collect()
            })
            .unwrap_or_default();
        context_menu::set_run_pill_results(titles);
        let items = context_menu::run_pill_items();
        let mut menu = ContextMenu::new(
            &mut self.engine,
            MenuSubject::RunPill { document },
            at,
            items,
        );
        let enabled = self.enabled_items(&menu);
        menu.step(&enabled, 1);
        self.menu = Some(menu);
        self.submenu = None;
        true
    }

    /// **Open one of a run's results as a tab.**
    ///
    /// Through `open_artifact_tab`, the one primitive — so a result reached
    /// from a pill, from the run's own Result view and from the Artifacts
    /// column all land in the same tab. The device holding the bytes is named
    /// here (D27) because a device's name is this window's to resolve and an
    /// identity never derives from one.
    pub(crate) fn open_run_pill_result(&mut self, document: DocumentId, index: usize) -> bool {
        let Some((run, result)) =
            self.run_pill_states
                .get(&document.to_storage())
                .and_then(|state| {
                    state
                        .results
                        .get(index)
                        .cloned()
                        .map(|result| (state.run, result))
                })
        else {
            return false;
        };
        let here = self.this_device == Some(result.held_by);
        let held_elsewhere = (!here).then(|| self.device_names.get(&result.held_by).cloned());
        self.open_artifact_tab(koru_artifacts_ui::OpenedArtifact {
            version: result.artifact,
            title: result.title.as_str().to_owned(),
            size_bytes: result.size_bytes,
            produced_by: Some(run),
            held_elsewhere,
        })
    }

    /// Compose every resolved run's caption and push it to the leaves.
    ///
    /// The caption is built here rather than in the worker because it depends
    /// on two things the worker does not hold: the language, and **which
    /// device this is** — D16's rule is that the executor is named where it is
    /// not running, so the same run says different things on two machines from
    /// one stored record.
    pub(crate) fn recompose_run_pill_captions(&mut self) -> bool {
        let lang = crate::format::lang();
        let here = self.this_device;
        let names = self.device_names.clone();
        let captions: Vec<(String, String)> = self
            .run_pill_states
            .iter()
            .map(|(key, state)| {
                (
                    key.clone(),
                    state.caption(lang, here, |device| names.get(&device).cloned()),
                )
            })
            .collect();
        // A run executing on a device this window has never been introduced to
        // shows its state alone. Asking the agent once for the linked-device
        // list is what turns that into a name; asking again every frame is not.
        let unnamed = self.run_pill_states.values().any(|state| {
            state
                .device
                .is_some_and(|device| !names.contains_key(&device))
        });
        if unnamed {
            self.request_device_names_if_needed();
        }
        let mut changed = false;
        for (key, caption) in captions {
            if self.entity_titles.get(&key) != Some(&caption) {
                self.entity_titles.insert(key, caption);
                changed = true;
            }
        }
        if !changed {
            return false;
        }
        let titles = self.entity_titles.clone();
        let trashed = self.entity_trashed.clone();
        let live = self.entity_live();
        let mut acted = false;
        for tab in self.tabs_mut().iter_mut() {
            if let super::TabView::Leaf(leaf) = &mut tab.view {
                acted |= leaf.set_entity_titles(&titles, &trashed, &live);
            }
        }
        acted
    }

    /// When the window should look at its run pills again. `None` while
    /// nothing on screen is still moving — an idle surface contributes no
    /// clock.
    pub(crate) fn run_pill_deadline(&self) -> Option<std::time::Instant> {
        let unsettled = self.run_pills_wanted.iter().any(|(key, _)| {
            !self.run_pill_states.contains_key(key)
                || self
                    .run_pill_states
                    .get(key)
                    .is_some_and(|state| !state.status.is_terminal())
        });
        self.run_pill_worker.deadline(unsettled)
    }

    /// Open the historical run a pill points at.
    ///
    /// The pill names the run's *document*; the views are keyed by `RunId`.
    /// The caption cache already read that run's header to say what the pill
    /// says, so the mapping is a lookup rather than a round trip — and a
    /// pill whose run has not been read yet does nothing rather than opening
    /// an empty tab.
    pub(crate) fn open_run(&mut self, run: DocumentId, _where_: koru_editor::OpenWhere) -> bool {
        let Some(state) = self.run_pill_states.get(&run.to_storage()) else {
            return false;
        };
        let id = state.run;
        self.open_run_tab(id)
    }

    /// Drain a click or an Enter on a run pill.
    pub(crate) fn drain_run_pill_open(&mut self) -> bool {
        let asked = match self.active_view() {
            super::TabView::Leaf(leaf) => leaf.take_wants_run_open(),
            _ => None,
        };
        let Some((run, where_)) = asked else {
            return false;
        };
        self.open_run(run, where_)
    }

    pub(crate) fn drain_schedule_pill_open(&mut self) -> bool {
        let asked = match self.active_view() {
            super::TabView::Leaf(leaf) => leaf.take_wants_schedule_open(),
            _ => None,
        };
        let Some((schedule, _where_)) = asked else {
            return false;
        };
        if !koru_features::ai() {
            return false;
        }
        let Ok(schedule) = schedule.parse() else {
            return false;
        };
        self.reveal_schedule(schedule)
    }

    pub(super) fn reveal_schedule(&mut self, schedule: koru_delegate_core::ScheduleId) -> bool {
        // Schedules live in the Agents navigator and are made by Delegate:
        // both must be shown for there to be anywhere to reveal one.
        if !(koru_features::ai() && koru_features::agent_views()) {
            return false;
        }
        if !self.sidebar.is_open() {
            self.toggle_sidebar();
        }
        self.explore.show_agents();
        self.sync_code_visibility();
        let Some(node) = self.explore.agent_schedule_node(schedule) else {
            self.explore_stale = true;
            return true;
        };
        self.explore.set_selected(None);
        self.explore.select_only(node);
        self.explore_stale |= self.explore.reveal(node);
        self.relayout();
        self.explore.apply_reveal(self.regions.sidebar);
        self.explore.focus_tree(self.regions.sidebar);
        true
    }
}
