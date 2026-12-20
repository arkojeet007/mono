// SPDX-License-Identifier: MPL-2.0
//! Existing context elements only; display data never supplies opening authority.
//!
//! The selected Routine's runs, each opening its card or its conversation,
//! and — quietly, at the end — the access it runs under (P4.3 piece 4;
//! Steven's design, 2026-11-24).
use super::*;

pub(crate) const REFRESH_DETAIL: Key = Key::surface(SURFACE, "detail-refresh");
pub(crate) const EDIT_TIMING: Key = Key::surface(SURFACE, "detail-edit-timing");
pub(crate) const CHANGE_ACCESS: Key = Key::surface(SURFACE, "detail-change-access");
pub(crate) const ACCESS_DEFAULT: Key = Key::surface(SURFACE, "detail-access-default");
pub(crate) const ACCESS_WORKSPACE: Key = Key::surface(SURFACE, "detail-access-workspace");
pub(crate) const ACCESS_SAVE: Key = Key::surface(SURFACE, "detail-access-save");
pub(crate) const ACCESS_CANCEL: Key = Key::surface(SURFACE, "detail-access-cancel");
pub(crate) const OLDER_HISTORY: Key = Key::surface(SURFACE, "detail-occurrences-older");
pub(crate) fn occurrence_key(id: uuid::Uuid) -> Key {
    Key::model(id.as_u128(), "routine-occurrence")
}
pub(super) fn access_key(access: BotAccess) -> Key {
    match access {
        BotAccess::Default => ACCESS_DEFAULT,
        BotAccess::Workspace => ACCESS_WORKSPACE,
    }
}
pub(super) fn heading(
    data: &crate::bots::routines::detail::Data,
    schedule: ScheduleId,
    lang: Lang,
) -> Option<String> {
    let detail = data.held.as_ref().filter(|d| d.schedule_id == schedule)?;
    Some(match &detail.live {
        RoutineDetailLive::Current { name, .. } => name.as_str().to_owned(),
        RoutineDetailLive::NotLive {} => t(lang, Words::BotsRoutine).into(),
        RoutineDetailLive::Unavailable {} => t(lang, Words::BotsRoutineSetup).into(),
    })
}
/// The access choices, when they are open on the selected Routine.
fn form(all: &Data) -> Option<&control::AccessForm> {
    let selected = all.detail.selected.map(|(_, schedule)| schedule);
    all.controls
        .access
        .as_ref()
        .filter(|form| Some(form.schedule) == selected)
}
/// Whether *Change access* may be pressed: the Routine is paused, nothing is
/// with the owner, and the choices are not open already.
fn access_offered(all: &Data) -> bool {
    all.access_changeable && all.controllable() && form(all).is_none()
}
pub(super) fn keys(all: &Data, enabled_only: bool) -> Vec<Key> {
    let data = &all.detail;
    if data.selected.is_none() {
        return vec![];
    }
    let mut keys = Vec::new();
    if let Some(snapshot) = &data.snapshot {
        keys.extend(
            snapshot
                .occurrences
                .iter()
                .filter(|o| o.message.is_some() && (!enabled_only || data.navigable))
                .map(|o| occurrence_key(o.id)),
        );
        if snapshot.next.is_some() && (!enabled_only || !data.loading) {
            keys.push(OLDER_HISTORY);
        }
    }
    if let Some(detail) = &data.held {
        if matches!(detail.live, RoutineDetailLive::Current { .. }) {
            if !enabled_only || all.timing {
                keys.push(EDIT_TIMING);
            }
            if !enabled_only || access_offered(all) {
                keys.push(CHANGE_ACCESS);
            }
        }
        if form(all).is_some() {
            if !enabled_only || !all.controls.busy() {
                keys.extend([ACCESS_DEFAULT, ACCESS_WORKSPACE, ACCESS_CANCEL]);
                if !enabled_only || data.navigable {
                    keys.push(ACCESS_SAVE);
                }
            }
        }
    }
    if (data.stale || data.notice.is_some()) && (!enabled_only || !data.loading) {
        keys.push(REFRESH_DETAIL);
    }

    keys
}
pub(super) fn action(all: &Data, key: Key) -> Option<Action> {
    let data = &all.detail;
    if !keys(all, true).contains(&key) {
        return None;
    }
    match key {
        REFRESH_DETAIL => return Some(Action::RefreshDetail),
        OLDER_HISTORY => return Some(Action::OlderHistory),
        EDIT_TIMING => return Some(Action::EditTiming),
        CHANGE_ACCESS => return Some(Action::ChangeAccess),
        ACCESS_DEFAULT => return Some(Action::ChooseAccess(BotAccess::Default)),
        ACCESS_WORKSPACE => return Some(Action::ChooseAccess(BotAccess::Workspace)),
        ACCESS_SAVE => return Some(Action::SaveAccess),
        ACCESS_CANCEL => return Some(Action::CancelAccess),
        _ => {}
    }
    if let Some(snapshot) = &data.snapshot {
        if let Some(occurrence) = snapshot
            .occurrences
            .iter()
            .find(|o| o.message.is_some() && occurrence_key(o.id) == key)
        {
            if occurrence.reply.is_some() && occurrence.card.is_some() {
                return Some(Action::Review(occurrence.id));
            }
            return Some(Action::Open(snapshot.thread));
        }
    }
    None
}
pub(super) fn content(all: &Data, surface: &Surface, engine: &mut TextEngine, lang: Lang) -> El {
    let data = &all.detail;
    let mut content = col("Selected Routine detail").gap(Space::S1);
    if let Some(notice) = data.notice {
        content = content.child(line(t(lang, notice)));
    }
    if data.loading {
        content = content.child(line(t(lang, Words::BotsLoading)));
    }
    if data.stale && data.notice != Some(Words::BotsRoutinesStale) {
        content = content.child(line(t(lang, Words::BotsRoutinesStale)));
    }
    // **Its runs** (2026-11-24): what each run found, when, and a mark for
    // what it asked of the person. A run with a result opens its card.
    content = content.child(
        text(t(lang, Words::BotsRoutineRuns).to_uppercase())
            .named("Routine history heading")
            .semantics(Role::Heading)
            .name(Words::BotsRoutineRuns)
            .role(roles::META)
            .ink(Ink::Secondary)
            .emphasis(true)
            .pad_top(Space::S2),
    );
    if let Some(snapshot) = &data.snapshot {
        if snapshot.occurrences.is_empty() {
            content = content.child(line(t(lang, Words::BotsRoutineNothingRan)));
        }
        for item in &snapshot.occurrences {
            content = content.child(run(item, data.navigable, lang));
        }
        if snapshot.next.is_some() {
            content = content.child(row("Older Routine occurrences").child(surface.button(
                engine,
                OLDER_HISTORY,
                t(lang, Words::BotsRoutineHistoryOlder).into(),
                data.loading,
            )));
        }
    }
    // **The rest, kept quiet below its runs**: when it is next due and in
    // which time zone, and the access it runs under now and was set up with.
    if let Some(detail) = &data.held {
        if let RoutineDetailLive::Current {
            next, owner_zone, ..
        } = &detail.live
        {
            content = content.child(
                line(match next {
                    RoutineNextObservation::Exact { at_ms } => {
                        if koru_recurrence::Occurrence::from_instant_ms(*at_ms).is_ok() {
                            fill(t(lang, Words::BotsRoutineNextAt), &[&date(lang, *at_ms)])
                        } else {
                            t(lang, Words::BotsRoutineDateUnavailable).into()
                        }
                    }
                    RoutineNextObservation::OwnerLocal {} => {
                        t(lang, Words::BotsRoutineNextOwnerLocal).into()
                    }
                    RoutineNextObservation::Inactive {} => {
                        t(lang, Words::BotsRoutineNextInactive).into()
                    }
                    RoutineNextObservation::Unavailable {} => {
                        t(lang, Words::BotsRoutineNextUnavailable).into()
                    }
                })
                .pad_top(Space::S2),
            );
            content = content.child(line(zone_words(lang, owner_zone)));
            // **What it runs as** (2026-11-26): changed in its Edit dialog,
            // or by its Bot.
            content = content.child(line(runs_as(lang, &detail.run)));
        }
        // The access the owner last confirmed: the list row's, which a
        // saved change updates at once, else the detail's.
        let now = all
            .page
            .as_ref()
            .and_then(|page| {
                page.items
                    .iter()
                    .find(|item| Some(item.schedule_id) == all.expanded)
            })
            .map_or(&detail.access, |item| &item.grant);
        content = content.child(line(access_now(lang, now)));
        content = content.child(line(match (detail.access.access, &all.home) {
            (BotAccess::Default, _) => t(lang, Words::BotsRoutineAccessAsks).to_owned(),
            (BotAccess::Workspace, Some(home)) => {
                fill(t(lang, Words::BotsRoutineAccessAnyPage), &[home.as_str()])
            }
            (BotAccess::Workspace, None) => t(lang, Words::BotsRoutineAccessAnyPageHome).to_owned(),
        }));
        let count = detail.access_at_setup.selected_page_count.to_string();
        content = content.child(line(match detail.access_at_setup.access {
            BotAccess::Default => fill(t(lang, Words::BotsRoutineAccessDefault), &[&count]),
            BotAccess::Workspace => t(lang, Words::BotsRoutineAccessWorkspace).into(),
        }));
        let live = matches!(detail.live, RoutineDetailLive::Current { .. });
        if let Some(form) = form(all) {
            content = content.child(access_form(all, form, surface, engine, lang));
        } else if live {
            content = content.child(row("Routine access change").child(surface.button(
                engine,
                CHANGE_ACCESS,
                t(lang, Words::BotsRoutineChangeAccess).into(),
                !access_offered(all),
            )));
            if !all.access_changeable && !data.loading && !data.stale {
                content = content.child(line(t(lang, Words::BotsRoutineErrPauseForAccess)));
            }
        }
    }
    if data.stale || data.notice.is_some() {
        content = content.child(row("Refresh selected Routine").child(surface.button(
            engine,
            REFRESH_DETAIL,
            t(lang, Words::BotsRoutinesRefresh).into(),
            data.loading,
        )));
    }
    content
}

/// Only known engine codes become copy. Never display provider diagnostics.
fn failure_reason(reason: Option<&str>) -> Words {
    match reason {
        Some("provider") => Words::BotsRoutineFailureProvider,
        Some("missing_executable") => Words::TerminalManagedInstallRequired,
        Some("provider_version") => Words::TerminalManagedProviderIncompatible,
        Some("provider_timeout") => Words::RunFailureTimedOut,
        Some("provider_handshake") => Words::BotsRoutineFailureHandshake,
        Some("provider_exited") => Words::TerminalManagedProviderFailed,
        Some("model_unavailable") => Words::BotsRoutineModelUnavailable,
        Some("reasoning_rejected") => Words::AiAgentReasoningRejected,
        Some("configuration") => Words::BotsRoutineFailureConfiguration,
        Some("context") => Words::BotsRoutineFailureContext,
        Some("input") => Words::BotsRoutineFailureInput,
        Some("retirement") => Words::BotsRoutineFailureRetirement,
        Some("authentication_required") => Words::BotsEngineAuthRequired,
        Some("memory_in_trash") => Words::BotsEngineMemoryInTrash,
        Some("unsupported") => Words::BotsEngineAgentUnsupported,
        Some("run_ended") => Words::BotsEngineRunEnded,
        Some("setup") => Words::BotsEngineCouldNotStart,
        _ => Words::RunFailureUnknown,
    }
}

/// **One run**: a mark for what it asked of the person, what it found in
/// one line, and when.
fn run(item: &koru_api_client::bot_routines::Occurrence, navigable: bool, lang: Lang) -> El {
    use koru_draw::icons;
    let needed_you = matches!(
        item.review.as_deref(),
        Some("pending" | "handled" | "skipped")
    ) || item.state == "needs_you";
    let failure = (item.state == "failed").then(|| t(lang, failure_reason(item.reason.as_deref())));
    let (glyph, tint) = if failure.is_some() {
        (icons::WARNING, koru_draw::theme::Surface::Hover)
    } else if needed_you {
        (icons::BELL, koru_draw::theme::Surface::Selected)
    } else if item.preview.is_some() {
        (icons::NOTE, koru_draw::theme::Surface::Hover)
    } else {
        (icons::MINUS, koru_draw::theme::Surface::Hover)
    };
    let title = item
        .preview
        .as_ref()
        .filter(|_| failure.is_none())
        .and_then(|preview| first_line(&preview.markdown))
        .unwrap_or_else(|| {
            t(
                lang,
                match item.state.as_str() {
                    "missed" => Words::BotsRoutineMissedShort,
                    "skipped" => Words::BotsRoutineSkippedBusyShort,
                    "queued" => Words::RunStatusCreated,
                    "running" => Words::RunStatusRunning,
                    "needs_you" => Words::ChatsStatusNeedsYou,
                    "answered" => Words::RunStatusCompleted,
                    "cancelled" => Words::RunStatusCancelled,
                    _ => Words::RunStatusFailed,
                },
            )
            .to_owned()
        });
    let when = if item.manual {
        format!(
            "{} · {}",
            date(lang, item.occurrence_ms),
            t(lang, Words::BotsRoutineRunNow)
        )
    } else {
        date(lang, item.occurrence_ms)
    };
    let mut words = col("Run words").fill().child(
        text(title.clone())
            .named("Routine result preview")
            .role(roles::ROW)
            .wrap(),
    );
    if let Some(reason) = failure {
        words = words.child(
            text(reason)
                .named("Run failure reason")
                .role(roles::META)
                .wrap(),
        );
    }
    let mut entry = row("Routine occurrence")
        .gap(Space::S2)
        .items_start()
        .pad_y(Space::S1)
        .radius(koru_draw::theme::Radius::S)
        .child(
            row("Run mark")
                .w(koru_draw::el::Length::Runtime(22.0, "run mark"))
                .h(koru_draw::el::Length::Runtime(22.0, "run mark"))
                .radius(koru_draw::theme::Radius::M)
                .bg(tint)
                .items_center()
                .child(spacer())
                .child(
                    koru_draw::el::icon(glyph, koru_draw::theme::IconSize::S)
                        .decorative()
                        .ink(if failure.is_some() {
                            Ink::Notice
                        } else {
                            Ink::Secondary
                        }),
                )
                .child(spacer()),
        )
        .child(
            words.child(
                text(when.clone())
                    .named("Run time")
                    .role(roles::META)
                    .ink(Ink::Secondary),
            ),
        );
    if item.message.is_some() {
        entry = entry
            .id(occurrence_key(item.id))
            .hit()
            .focusable()
            .disabled(!navigable)
            .states(&super::LINK_STATES)
            .semantics(Role::Button)
            .name_text(match failure {
                Some(reason) => format!("{title}. {reason} {when}"),
                None => format!("{title}, {when}"),
            });
    }
    entry
}

/// A result's first line, without its Markdown marks.
fn first_line(markdown: &str) -> Option<String> {
    let line = markdown
        .lines()
        .map(|line| {
            line.trim()
                .trim_start_matches(['#', '>', '-', '*', ' '])
                .trim()
        })
        .find(|line| !line.is_empty())?;
    Some(line.replace("**", "").replace('`', ""))
}

/// The time zone a Routine's times are in: a named zone, this computer's
/// when this computer owns it, or the owner's own.
pub(crate) fn zone_words(lang: Lang, zone: &RoutineOwnerZoneObservation) -> String {
    let value = match zone {
        RoutineOwnerZoneObservation::Fixed { iana } => iana.clone(),
        RoutineOwnerZoneObservation::ThisComputer { iana } => fill(
            t(lang, Words::BotsRoutineZoneThisComputer),
            &[iana.as_str()],
        ),
        RoutineOwnerZoneObservation::OwnerLocal {} => {
            t(lang, Words::BotsRoutineZoneOwnerLocal).to_owned()
        }
    };
    fill(t(lang, Words::BotsRoutineZone), &[&value])
}
/// The two approved choices, what each means, and Save.
fn access_form(
    all: &Data,
    form: &control::AccessForm,
    surface: &Surface,
    engine: &mut TextEngine,
    lang: Lang,
) -> El {
    let saving = all.controls.busy();
    let mut choices = row("Routine access choices").gap(Space::S1);
    for (access, words) in [
        (BotAccess::Default, Words::BotsRoutineAccessChoiceDefault),
        (
            BotAccess::Workspace,
            Words::BotsRoutineAccessChoiceWorkspace,
        ),
    ] {
        choices = choices.child(
            surface
                .button(engine, access_key(access), t(lang, words).into(), saving)
                .selected(form.access == access),
        );
    }
    let group = col("Routine access form")
        .semantics(Role::Group)
        .name(Words::BotsRoutineChangeAccess)
        .gap(Space::S1)
        .child(choices)
        .child(line(match (form.access, &all.home) {
            (BotAccess::Default, _) => t(lang, Words::BotsRoutineAccessAsks).to_owned(),
            (BotAccess::Workspace, Some(home)) => {
                fill(t(lang, Words::BotsRoutineAccessAnyPage), &[home.as_str()])
            }
            (BotAccess::Workspace, None) => t(lang, Words::BotsRoutineAccessAnyPageHome).to_owned(),
        }))
        .child(line(t(lang, Words::BotsRoutineAccessStartsDefault)));

    group.child(
        row("Routine access actions")
            .gap(Space::S1)
            .child(
                surface.button(
                    engine,
                    ACCESS_SAVE,
                    t(
                        lang,
                        if saving {
                            Words::BotsRoutineSaving
                        } else {
                            Words::BotsRoutineSave
                        },
                    )
                    .into(),
                    saving || !all.detail.navigable,
                ),
            )
            .child(surface.button(
                engine,
                ACCESS_CANCEL,
                t(lang, Words::BotsDialogCancel).into(),
                saving,
            )),
    )
}

/// **The model and effort a Routine runs as**, as its page says them: each
/// *Default* when it is the agent's own (2026-11-26).
pub(crate) fn runs_as(lang: Lang, run: &koru_ai_core::bots::routines::RoutineRun) -> String {
    use koru_ai_ui::agent_catalog::config::effort;
    let model = run
        .model
        .clone()
        .unwrap_or_else(|| t(lang, Words::AiModelAgentDefault).to_owned());
    let effort = effort::word(
        lang,
        crate::bots::view::routine_modal::form::effort_of(run.effort.as_deref()),
    );
    fill(t(lang, Words::BotsRoutineRunsAs), &[&model, &effort])
}

/// **What a run took and spent, for its row's tooltip** (Steven,
/// 2026-11-26: "show the time it took for a routine to complete and the
/// tokens used … and also show where the tool time spend went"): its time;
/// every token count its agent reported, in full; and its tool calls by
/// kind, most time first, as the reply's work summary groups them. `None`
/// when nothing was measured.
pub(crate) fn run_tooltip(
    lang: Lang,
    report: &koru_ai_core::bots::routines::RoutineRunReport,
) -> Option<String> {
    use koru_i18n::number::decimal;
    let mut lines = Vec::new();
    if let Some(ms) = report.took_ms {
        lines.push(fill(
            t(lang, Words::BotsRunTook),
            &[&koru_i18n::time::elapsed(lang, ms)],
        ));
    }
    if let Some(tokens) = &report.tokens {
        let mut parts = Vec::new();
        for (count, words) in [
            (tokens.input, Words::BotsRunTokensIn),
            (tokens.output, Words::BotsRunTokensOut),
            (tokens.cache_read, Words::BotsRunTokensCacheRead),
            (tokens.cache_write, Words::BotsRunTokensCacheWrite),
            (tokens.reasoning, Words::BotsRunTokensReasoning),
            (tokens.model_calls, Words::BotsRunModelCalls),
        ] {
            if let Some(count) = count {
                parts.push(fill(t(lang, words), &[&decimal(lang, count)]));
            }
        }
        if let Some(model) = &tokens.model {
            parts.push(model.clone());
        }
        if !parts.is_empty() {
            lines.push(parts.join(" · "));
        }
    }
    // Where the tool time went: by kind, the slowest first.
    let mut kinds: Vec<(&str, u64, u64)> = Vec::new();
    for tool in &report.tools {
        match kinds.iter_mut().find(|(kind, _, _)| *kind == tool.kind) {
            Some(kind) => {
                kind.1 += 1;
                kind.2 += tool.ms;
            }
            None => kinds.push((&tool.kind, 1, tool.ms)),
        }
    }
    kinds.sort_by_key(|(_, _, ms)| std::cmp::Reverse(*ms));
    for (kind, calls, ms) in kinds.into_iter().take(4) {
        let (one, many) = match kind {
            "command_execution" => (Words::AiAgentRanCommand, Words::AiStepCommandMany),
            "file_change" => (Words::AiStepEditOne, Words::AiStepEditMany),
            "web_search" => (Words::AiStepWebOne, Words::AiStepWebMany),
            _ => (Words::AiAgentUsedTool, Words::AiStepToolMany),
        };
        let what = if calls == 1 {
            t(lang, one).to_owned()
        } else {
            fill(t(lang, many), &[&decimal(lang, calls)])
        };
        lines.push(format!("{what} · {}", koru_i18n::time::elapsed(lang, ms)));
    }
    (!lines.is_empty()).then(|| lines.join("\n"))
}

#[cfg(test)]
mod run_tooltip_tests {
    use super::*;
    use koru_ai_core::bots::routines::{RoutineRunReport, RunTokens, RunToolTime};

    /// **A run's tooltip says what it took and spent** (2026-11-26): its
    /// time, each count its agent gave in full, and its tool time by kind,
    /// the slowest first; a count the agent did not give is left out.
    #[test]
    fn a_runs_tooltip_says_its_time_tokens_and_tool_time() {
        let tool = |kind: &str, ms| RunToolTime {
            label: "x".into(),
            kind: kind.into(),
            ms,
            succeeded: true,
        };
        let report = RoutineRunReport {
            took_ms: Some(581_040),
            active_ms: Some(580_000),
            tokens: Some(RunTokens {
                input: Some(1_942_088),
                output: Some(34_681),
                cache_read: Some(1_803_648),
                reasoning: Some(25_023),
                model_calls: Some(24),
                model: Some("grok-4.7-build".into()),
                ..Default::default()
            }),
            tools: vec![
                tool("mcp_tool", 20_000),
                tool("command_execution", 90_000),
                tool("command_execution", 30_000),
            ],
            tools_more: 0,
            ..Default::default()
        };
        let text = run_tooltip(Lang::En, &report).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines[0].starts_with("Took "), "{text}");
        assert_eq!(
            lines[1],
            "1,942,088 in · 34,681 out · 1,803,648 read from cache · 25,023 reasoning · 24 model calls · grok-4.7-build"
        );
        assert!(lines[2].starts_with("Ran 2 commands · "), "{text}");
        assert!(lines[3].starts_with("Used a tool · "), "{text}");
        assert!(!text.contains("written to cache"), "not given, not said");
        assert_eq!(run_tooltip(Lang::En, &RoutineRunReport::default()), None);
    }
}
