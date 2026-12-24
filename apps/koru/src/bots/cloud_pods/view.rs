// SPDX-License-Identifier: MPL-2.0

//! Element tree for the unified Cloud Pods Manager tab (`07` + `05`),
//! constructed strictly from `koru_draw::el` primitives, theme tokens,
//! `FaceLeaf`, and `ButtonLeaf`.

use super::overlap::{
    WarningKind, format_disk_gb, format_pods_summary, pod_active_limit, pod_hosted_count,
    pod_low_disk, pod_tier_label,
};
use super::state::{BotLiveState, HostedBotRow, State};
use super::{Control, LIST, RenameDraft};
use crate::bots::{faces::FaceLeaf, view::controls::ButtonLeaf};
use koru_draw::{
    el::{
        Action as ElAction, El, ElState, FrameCx, Interaction, Leaf, Look, Ring, Role, StateRecipe,
        col, divider, icon, leaf, row, scroll_y, spacer, text,
    },
    geometry::Rect,
    icons, scene,
    text::TextEngine,
    theme::{FontWeight, IconSize, Ink, Line, Metric, Radius, Space, Surface, roles},
};
use koru_i18n::{Key as Words, Lang, fill, t};
use koru_ui::{button::ActionStyle, el_leaves::TextInputLeaf, text_input::InputStyle};
use vello::{Scene, kurbo::Affine};

const BOT_FACE: Metric = Metric::new("CLOUD_PODS_BOT_FACE", 30.);

static CARD_STATES: StateRecipe = StateRecipe {
    name: "cloud pod card",
    base: Look::bg(Surface::Raised),
    selected: Look::bg(Surface::Selected),
    hover: Look::bg(Surface::Hover),
    pressed: Look::bg(Surface::Hover),
    selected_hover: Look::bg(Surface::Selected),
    selected_pressed: Look::bg(Surface::Selected),
    disabled: Look::NONE,
    focus: Some(Ring::Line(Line::Focus)),
};

static ROW_STATES: StateRecipe = StateRecipe {
    name: "cloud pod action row",
    base: Look::NONE,
    selected: Look::bg(Surface::Selected),
    hover: Look::bg(Surface::Hover),
    pressed: Look::bg(Surface::Hover),
    selected_hover: Look::bg(Surface::Selected),
    selected_pressed: Look::bg(Surface::Selected),
    disabled: Look::NONE,
    focus: Some(Ring::Line(Line::Focus)),
};

struct StatusDot(DotTone);

#[derive(Clone, Copy)]
enum DotTone {
    Success,
    Notice,
    Muted,
}

impl Leaf for StatusDot {
    fn measure(&self, _: Option<f32>) -> (f32, f32) {
        (8., 8.)
    }

    fn paint(
        &self,
        scene: &mut Scene,
        root: Affine,
        _: &mut TextEngine,
        at: Rect,
        cx: &FrameCx,
        _: ElState,
    ) {
        let p = cx.palette();
        let color = match self.0 {
            DotTone::Success => p.success,
            DotTone::Notice => p.notice_fg,
            DotTone::Muted => p.text_dim,
        };
        let (x, y) = at.centre();
        scene::fill(scene, root, color, &scene::circle(x, y, 3.5));
    }
}

struct MeterBar {
    fraction: f32,
    warning: bool,
}

impl Leaf for MeterBar {
    fn measure(&self, _: Option<f32>) -> (f32, f32) {
        (0., 6.)
    }

    fn paint(
        &self,
        scene: &mut Scene,
        root: Affine,
        _: &mut TextEngine,
        at: Rect,
        cx: &FrameCx,
        _: ElState,
    ) {
        let p = cx.palette();
        let track = scene::rrect(at.x, at.y, at.w, at.h, 3.);
        scene::fill(scene, root, p.panel_border, &track);
        let fill_w =
            (at.w * self.fraction.clamp(0., 1.)).max(if self.fraction > 0. { 6. } else { 0. });
        if fill_w > 0. {
            let color = if self.warning { p.notice_fg } else { p.accent };
            scene::fill(
                scene,
                root,
                color,
                &scene::rrect(at.x, at.y, fill_w.min(at.w), at.h, 3.),
            );
        }
    }
}

fn target(el: El, control: Control, label: String, controls: &mut Vec<Control>) -> El {
    controls.push(control.clone());
    el.id(control.key())
        .hit()
        .focusable()
        .semantics(Role::Button)
        .name_text(label)
        .action(ElAction::Click)
        .action(ElAction::Focus)
}

fn button(
    engine: &mut TextEngine,
    control: Control,
    label: String,
    style: ActionStyle,
    controls: &mut Vec<Control>,
    cx: Interaction,
) -> El {
    let key = control.key();
    let leaf_el = ButtonLeaf::new(
        engine,
        label.clone(),
        style,
        cx.hot == Some(key),
        cx.focused == Some(key),
    );
    target(
        leaf("Cloud Pods button", leaf_el).decorative(),
        control,
        label,
        controls,
    )
}

fn pill(label: impl Into<String>, bg: Surface, ink: Ink) -> El {
    row("Capacity pill")
        .bg(bg)
        .radius(Radius::S)
        .pad_x(Space::S1_5)
        .pad_y(Space::S0_5)
        .items_center()
        .child(text(label).role(roles::META).ink(ink).truncate())
}

fn region_label(region: &str) -> String {
    match region {
        "us" => "US".into(),
        "eu" => "EU".into(),
        "ap-south" => "AP".into(),
        other => other.to_ascii_uppercase(),
    }
}

pub(super) fn build(
    state: &State,
    rename: Option<&RenameDraft>,
    caret_on: bool,
    engine: &mut TextEngine,
    lang: Lang,
    width: f32,
    scroll: f32,
    cx: Interaction,
) -> (El, Vec<Control>) {
    let mut controls = Vec::new();
    let snap = &state.snapshot;

    let online_pods = snap.pods.iter().filter(|p| p.status == "online").count();
    let total_hosted: usize = snap
        .pods
        .iter()
        .map(|p| usize::from(pod_hosted_count(p)))
        .sum();
    let total_active: usize = snap
        .pods
        .iter()
        .map(|p| usize::from(p.active_now.unwrap_or(0)))
        .sum::<usize>()
        .max(
            snap.bots
                .iter()
                .filter(|b| b.state == BotLiveState::Working)
                .count(),
        );
    let total_queued: usize = snap
        .pods
        .iter()
        .map(|p| usize::from(p.queued_now.unwrap_or(0)))
        .sum::<usize>()
        .max(
            snap.bots
                .iter()
                .filter(|b| matches!(b.state, BotLiveState::Queued(_)))
                .count(),
        );

    let summary = format_pods_summary(lang, online_pods, total_hosted, total_active, total_queued);

    let mut header_actions = row("Cloud Pods header actions")
        .gap(Space::S2)
        .items_center();
    if snap.can_manage_subscriptions {
        header_actions = header_actions.child(button(
            engine,
            Control::ManageSubscriptions,
            format!("{} ↗", t(lang, Words::CloudPodsManageSubscriptions)),
            ActionStyle::Secondary,
            &mut controls,
            cx,
        ));
    }
    header_actions = header_actions.child(button(
        engine,
        Control::AddPod,
        format!("+ {}", t(lang, Words::CloudPodsAddPod)),
        ActionStyle::Primary,
        &mut controls,
        cx,
    ));

    let badge_tile = row("Cloud Pods badge")
        .w(Metric::new("CLOUD_PODS_ICON_BOX", 34.))
        .h(Metric::new("CLOUD_PODS_ICON_BOX", 34.))
        .radius(Radius::M)
        .bg(Surface::Selected)
        .items_center()
        .child(spacer())
        .child(
            icon(icons::CLOUD, IconSize::M)
                .decorative()
                .ink(Ink::Accent),
        )
        .child(spacer());

    let header = row("Cloud Pods header")
        .pad_x(Space::S5)
        .pad_y(Space::S4)
        .gap(Space::S3)
        .items_center()
        .child(badge_tile)
        .child(
            col("Cloud Pods title")
                .fill()
                .gap(Space::S0_5)
                .child(
                    text(t(lang, Words::CloudPodsTitle))
                        .role(roles::POPOVER_HEADING)
                        .weight(FontWeight::SemiBold)
                        .truncate(),
                )
                .child(
                    text(summary)
                        .role(roles::META)
                        .ink(Ink::Secondary)
                        .truncate(),
                ),
        )
        .child(header_actions);

    let mut root = col("Cloud Pods page")
        .child(header)
        .child(divider(Line::Divider));

    if snap.pods.is_empty() {
        let empty = col("Cloud Pods empty state")
            .pad(Space::S6)
            .gap(Space::S3)
            .items_center()
            .child(
                col("Cloud Pods empty card")
                    .bg(Surface::Raised)
                    .radius(Radius::L)
                    .pad(Space::S6)
                    .gap(Space::S3)
                    .max_w(Metric::new("CLOUD_PODS_EMPTY_W", 460.))
                    .child(
                        row("Empty heading")
                            .gap(Space::S2)
                            .items_center()
                            .child(
                                icon(icons::CLOUD, IconSize::L)
                                    .decorative()
                                    .ink(Ink::Accent),
                            )
                            .child(
                                text(t(lang, Words::CloudPodsEmptyTitle))
                                    .role(roles::POPOVER_HEADING)
                                    .weight(FontWeight::SemiBold),
                            ),
                    )
                    .child(
                        text(t(lang, Words::CloudPodsEmptyBody))
                            .role(roles::ROW)
                            .ink(Ink::Secondary)
                            .wrap(),
                    )
                    .child(row("Empty CTA").pad_top(Space::S1).child(button(
                        engine,
                        Control::AddPod,
                        format!("+ {}", t(lang, Words::CloudPodsAddPod)),
                        ActionStyle::Primary,
                        &mut controls,
                        cx,
                    ))),
            );
        root = root.child(
            scroll_y("Cloud Pods scroll")
                .id(LIST)
                .offset(scroll)
                .scrollbar()
                .fill()
                .child(empty),
        );
        return (root, controls);
    }

    let left = build_pods_rail(state, lang, &mut controls);
    let center = build_bots_column(state, engine, lang, &mut controls, cx);
    let right = build_capacity_column(state, rename, caret_on, engine, lang, &mut controls, cx);

    let body = if width >= 980. {
        row("Cloud Pods columns")
            .pad(Space::S4)
            .gap(Space::S4)
            .items_start()
            .child(left.w(Metric::new("CLOUD_PODS_RAIL_W", 268.)))
            .child(center.fill())
            .child(right.w(Metric::new("CLOUD_PODS_RIGHT_W", 320.)))
    } else if width >= 660. {
        row("Cloud Pods two columns")
            .pad(Space::S4)
            .gap(Space::S4)
            .items_start()
            .child(left.w(Metric::new("CLOUD_PODS_RAIL_W", 240.)))
            .child(
                col("Cloud Pods stack")
                    .fill()
                    .gap(Space::S4)
                    .child(center)
                    .child(right),
            )
    } else {
        col("Cloud Pods single column")
            .pad(Space::S4)
            .gap(Space::S4)
            .child(left)
            .child(center)
            .child(right)
    };

    root = root.child(
        scroll_y("Cloud Pods scroll")
            .id(LIST)
            .offset(scroll)
            .scrollbar()
            .fill()
            .child(body),
    );
    (root, controls)
}

fn build_pods_rail(state: &State, lang: Lang, controls: &mut Vec<Control>) -> El {
    let snap = &state.snapshot;
    let mut rail = col("Your Pods rail").gap(Space::S2_5).child(
        text(
            fill(
                t(lang, Words::CloudPodsYourPods),
                &[&snap.pods.len().to_string()],
            )
            .to_uppercase(),
        )
        .role(roles::META)
        .ink(Ink::Secondary)
        .weight(FontWeight::SemiBold),
    );

    for pod in &snap.pods {
        let selected = state.selected_pod.as_deref() == Some(pod.id.as_str());
        let active_warning = snap.active_warning(pod);
        let dot = if active_warning.is_some() {
            DotTone::Notice
        } else if pod.status != "online" && pod.status != "full" {
            DotTone::Muted
        } else {
            DotTone::Success
        };

        let mut region_disk = region_label(&pod.region);
        if let Some(free_mb) = pod.disk_free_mb {
            let free = fill(
                t(lang, Words::CloudPodsDiskFree),
                &[&format_disk_gb(free_mb)],
            );
            region_disk.push_str(&format!(" · {free}"));
        }
        let hosted = pod_hosted_count(pod);
        let hosted_pill = match pod.hosted_limit {
            Some(limit) => fill(
                t(lang, Words::CloudPodsHostedRatio),
                &[&hosted.to_string(), &limit.to_string()],
            ),
            None if hosted == 1 => t(lang, Words::CloudPodsHostedCountOne).to_owned(),
            None => fill(t(lang, Words::CloudPodsHostedCount), &[&hosted.to_string()]),
        };
        let active_limit = pod_active_limit(pod);
        let active_now = pod.active_now.unwrap_or(0);
        let queued_now = pod.queued_now.unwrap_or(0);
        let active_pill = if queued_now > 0 {
            fill(
                t(lang, Words::CloudPodsActiveRatioQueued),
                &[
                    &active_now.to_string(),
                    &active_limit.to_string(),
                    &queued_now.to_string(),
                ],
            )
        } else {
            fill(
                t(lang, Words::CloudPodsActiveRatio),
                &[&active_now.to_string(), &active_limit.to_string()],
            )
        };

        let active_at_once = fill(
            t(lang, Words::CloudPodsActiveAtOnce),
            &[&active_limit.to_string()],
        );
        let subtitle = match pod_tier_label(lang, pod) {
            Some(tier) => format!("{tier} · {active_at_once}"),
            None => active_at_once,
        };
        let mut card = col("Pod card")
            .radius(Radius::L)
            .pad(Space::S3)
            .gap(Space::S1_5)
            .states(&CARD_STATES)
            .selected(selected)
            .child(
                row("Pod header")
                    .gap(Space::S1_5)
                    .items_center()
                    .child(leaf("Pod status dot", StatusDot(dot)).decorative())
                    .child(
                        text(&pod.name)
                            .role(roles::ROW)
                            .weight(FontWeight::SemiBold)
                            .fill()
                            .truncate(),
                    )
                    .child(
                        text(region_disk)
                            .role(roles::META)
                            .ink(Ink::Secondary)
                            .truncate(),
                    ),
            )
            .child(
                text(subtitle)
                    .role(roles::META)
                    .ink(Ink::Secondary)
                    .truncate(),
            )
            .child(
                row("Pod capacity pills")
                    .gap(Space::S1_5)
                    .child(pill(hosted_pill, Surface::Chip, Ink::Primary))
                    .child(pill(
                        active_pill,
                        Surface::Chip,
                        if queued_now > 0 {
                            Ink::Notice
                        } else {
                            Ink::Secondary
                        },
                    )),
            );

        if let Some(warning_fp) = &active_warning {
            match warning_fp.kind {
                WarningKind::Overlap { .. } => {
                    if let Some(warning) = snap.overlaps.get(&pod.id) {
                        card = card.child(
                            row("Pod overlap badge")
                                .bg(Surface::Chip)
                                .radius(Radius::S)
                                .pad_x(Space::S2)
                                .pad_y(Space::S1)
                                .gap(Space::S1)
                                .items_center()
                                .child(
                                    icon(icons::WARNING, IconSize::S)
                                        .decorative()
                                        .ink(Ink::Notice),
                                )
                                .child(
                                    text(fill(
                                        t(lang, Words::CloudPodsOverlapBadge),
                                        &[&warning.routines.len().to_string(), &warning.time_label],
                                    ))
                                    .role(roles::META)
                                    .ink(Ink::Notice)
                                    .truncate(),
                                ),
                        );
                    }
                }
                WarningKind::LowDisk { .. } | WarningKind::Full { .. } => {
                    card = card.child(
                        row("Pod full badge")
                            .bg(Surface::Chip)
                            .radius(Radius::S)
                            .pad_x(Space::S2)
                            .pad_y(Space::S1)
                            .gap(Space::S1)
                            .items_center()
                            .child(
                                icon(icons::WARNING, IconSize::S)
                                    .decorative()
                                    .ink(Ink::Notice),
                            )
                            .child(
                                text(t(
                                    lang,
                                    if matches!(warning_fp.kind, WarningKind::LowDisk { .. }) {
                                        Words::CloudPodsLowDiskBadge
                                    } else {
                                        Words::CloudPodsPodFullBadge
                                    },
                                ))
                                .role(roles::META)
                                .ink(Ink::Notice)
                                .truncate(),
                            ),
                    );
                }
            }
        }

        rail = rail.child(target(
            card,
            Control::SelectPod(pod.id.clone()),
            pod.name.clone(),
            controls,
        ));
    }

    let subscribe_card = col("Subscribe to another Pod card")
        .radius(Radius::L)
        .pad(Space::S3)
        .gap(Space::S1)
        .states(&CARD_STATES)
        .child(
            row("Subscribe heading")
                .gap(Space::S1_5)
                .items_center()
                .child(icon(icons::PLUS, IconSize::S).decorative().ink(Ink::Accent))
                .child(
                    text(t(lang, Words::CloudPodsSubscribeAnother))
                        .role(roles::ROW)
                        .weight(FontWeight::SemiBold)
                        .ink(Ink::Accent)
                        .truncate(),
                ),
        )
        .child(
            text(t(lang, Words::CloudPodsSubscribeAnotherBody))
                .role(roles::META)
                .ink(Ink::Secondary)
                .wrap(),
        );
    rail.child(target(
        subscribe_card,
        Control::AddPod,
        t(lang, Words::CloudPodsSubscribeAnother).into(),
        controls,
    ))
}

fn build_bots_column(
    state: &State,
    engine: &mut TextEngine,
    lang: Lang,
    controls: &mut Vec<Control>,
    cx: Interaction,
) -> El {
    let Some(pod) = state.selected_pod() else {
        return col("No selected Pod");
    };
    let pod_bots: Vec<&HostedBotRow> = state
        .snapshot
        .bots
        .iter()
        .filter(|b| b.pod_id == pod.id)
        .collect();

    let mut column = col("Hosted bots column").gap(Space::S2_5).child(
        col("Hosted bots heading")
            .gap(Space::S0_5)
            .child(
                text(fill(
                    t(lang, Words::CloudPodsBotsOnPod),
                    &[&pod.name, &pod_bots.len().to_string()],
                ))
                .role(roles::POPOVER_HEADING)
                .weight(FontWeight::SemiBold),
            )
            .child(
                text(t(lang, Words::CloudPodsBalanceSubtitle))
                    .role(roles::META)
                    .ink(Ink::Secondary)
                    .wrap(),
            ),
    );

    if pod_bots.is_empty() {
        return column.child(
            col("Empty Pod bots")
                .bg(Surface::Raised)
                .radius(Radius::L)
                .pad(Space::S4)
                .child(
                    text(t(lang, Words::CloudPodsMoveNoBots))
                        .role(roles::ROW)
                        .ink(Ink::Secondary),
                ),
        );
    }

    let active_queued: Vec<&HostedBotRow> = pod_bots
        .iter()
        .copied()
        .filter(|b| matches!(b.state, BotLiveState::Working | BotLiveState::Queued(_)))
        .collect();
    let ready_paused: Vec<&HostedBotRow> = pod_bots
        .iter()
        .copied()
        .filter(|b| matches!(b.state, BotLiveState::Ready | BotLiveState::Paused))
        .collect();

    if !active_queued.is_empty() {
        column = column.child(
            text(
                fill(
                    t(lang, Words::CloudPodsGroupActiveQueued),
                    &[&active_queued.len().to_string()],
                )
                .to_uppercase(),
            )
            .role(roles::META)
            .ink(Ink::Secondary)
            .weight(FontWeight::SemiBold),
        );
        for bot in active_queued {
            column = column.child(build_bot_card(bot, engine, lang, controls, cx));
        }
    }

    if !ready_paused.is_empty() {
        let ready_count = ready_paused
            .iter()
            .filter(|b| b.state == BotLiveState::Ready)
            .count();
        let paused_count = ready_paused.len() - ready_count;
        let heading = match (ready_count > 0, paused_count > 0) {
            (true, true) => format!(
                "{} · {}",
                fill(
                    t(lang, Words::CloudPodsGroupReady),
                    &[&ready_count.to_string()]
                ),
                fill(
                    t(lang, Words::CloudPodsGroupPaused),
                    &[&paused_count.to_string()]
                ),
            ),
            (true, false) => fill(
                t(lang, Words::CloudPodsGroupReady),
                &[&ready_count.to_string()],
            ),
            _ => fill(
                t(lang, Words::CloudPodsGroupPaused),
                &[&paused_count.to_string()],
            ),
        };
        column = column.child(
            text(heading.to_uppercase())
                .role(roles::META)
                .ink(Ink::Secondary)
                .weight(FontWeight::SemiBold),
        );
        for bot in ready_paused {
            column = column.child(build_bot_card(bot, engine, lang, controls, cx));
        }
    }

    column
}

fn build_bot_card(
    bot: &HostedBotRow,
    engine: &mut TextEngine,
    lang: Lang,
    controls: &mut Vec<Control>,
    cx: Interaction,
) -> El {
    let mode_label = t(
        lang,
        if bot.light {
            Words::CloudPodsModeLight
        } else {
            Words::CloudPodsModeDesktop
        },
    );
    let (state_text, dot_tone, ink) = match bot.state {
        BotLiveState::Working => (
            t(lang, Words::CloudPodsStateWorking).to_owned(),
            Some(DotTone::Success),
            Ink::Success,
        ),
        BotLiveState::Queued(pos) => (
            fill(t(lang, Words::CloudPodsStateQueued), &[&pos.to_string()]),
            Some(DotTone::Notice),
            Ink::Notice,
        ),
        BotLiveState::Ready => (
            t(lang, Words::CloudPodsStateReady).to_owned(),
            None,
            Ink::Secondary,
        ),
        BotLiveState::Paused => (
            t(lang, Words::BotsPaused).to_owned(),
            Some(DotTone::Muted),
            Ink::Secondary,
        ),
    };
    let routines_text = if bot.enabled_routines == 1 {
        t(lang, Words::CloudPodsRoutineCountOne).to_owned()
    } else {
        fill(
            t(lang, Words::CloudPodsRoutineCountMany),
            &[&bot.enabled_routines.to_string()],
        )
    };

    let mut status_row = row("Bot status line").gap(Space::S1).items_center();
    if let Some(tone) = dot_tone {
        status_row = status_row.child(leaf("Bot state dot", StatusDot(tone)).decorative());
    }
    status_row = status_row
        .child(text(state_text).role(roles::META).ink(ink))
        .child(
            text(format!("· {routines_text}"))
                .role(roles::META)
                .ink(Ink::Secondary)
                .truncate(),
        );

    let identity = target(
        row("Hosted bot identity")
            .fill()
            .gap(Space::S2_5)
            .items_center()
            .radius(Radius::M)
            .pad(Space::S1)
            .states(&ROW_STATES)
            .child(
                leaf(
                    "Hosted bot face",
                    FaceLeaf::still(bot.avatar, &bot.name, BOT_FACE),
                )
                .decorative(),
            )
            .child(
                col("Hosted bot details")
                    .fill()
                    .gap(Space::S0_5)
                    .child(
                        row("Hosted bot title")
                            .gap(Space::S1_5)
                            .items_center()
                            .child(
                                text(&bot.name)
                                    .role(roles::ROW)
                                    .weight(FontWeight::SemiBold)
                                    .truncate(),
                            )
                            .child(pill(mode_label, Surface::Chip, Ink::Secondary)),
                    )
                    .child(status_row),
            ),
        Control::OpenBot(bot.id),
        bot.name.clone(),
        controls,
    );

    let mut actions = row("Hosted bot actions").gap(Space::S1_5).items_center();
    actions = actions.child(button(
        engine,
        Control::MoveBotLocal(bot.id),
        t(lang, Words::CloudPodsMoveToDevice).into(),
        ActionStyle::Secondary,
        controls,
        cx,
    ));
    let pause = bot.state != BotLiveState::Paused;
    let pause_label = t(
        lang,
        if pause {
            Words::BotsMenuPause
        } else {
            Words::BotsMenuResume
        },
    )
    .to_owned();
    actions = actions.child(button(
        engine,
        Control::ToggleBotPause { bot: bot.id, pause },
        pause_label,
        ActionStyle::Secondary,
        controls,
        cx,
    ));

    row("Hosted bot card")
        .bg(Surface::Raised)
        .radius(Radius::L)
        .pad_x(Space::S3)
        .pad_y(Space::S2)
        .gap(Space::S2)
        .items_center()
        .child(identity)
        .child(actions)
}

fn build_capacity_column(
    state: &State,
    rename: Option<&RenameDraft>,
    caret_on: bool,
    engine: &mut TextEngine,
    lang: Lang,
    controls: &mut Vec<Control>,
    cx: Interaction,
) -> El {
    let Some(pod) = state.selected_pod() else {
        return col("No capacity panel");
    };
    let hosted = pod_hosted_count(pod);
    let active_limit = pod_active_limit(pod);
    let active_now = pod.active_now.unwrap_or(0);
    let queued_now = pod.queued_now.unwrap_or(0);

    let mut meters = col("Pod usage meters")
        .bg(Surface::Raised)
        .radius(Radius::L)
        .pad(Space::S3)
        .gap(Space::S2_5);

    // Hosted bots meter
    let hosted_value = match pod.hosted_limit {
        Some(limit) => format!("{hosted} / {limit}"),
        None => hosted.to_string(),
    };
    let hosted_fraction = pod
        .hosted_limit
        .filter(|&l| l > 0)
        .map_or(0., |l| hosted as f32 / l as f32);
    meters = meters.child(meter_row(
        t(lang, Words::CloudPodsHostedBots),
        hosted_value,
        pod.hosted_limit.is_some().then_some(hosted_fraction),
        pod.hosted_limit.is_some_and(|l| hosted >= l),
    ));

    // Active right now meter (gracefully shown when active_limit or telemetry present)
    if pod.active_limit.is_some() || pod.active_now.is_some() || pod.queued_now.is_some() {
        let active_value = if queued_now > 0 {
            fill(
                t(lang, Words::CloudPodsMeterActiveQueued),
                &[
                    &active_now.to_string(),
                    &active_limit.to_string(),
                    &queued_now.to_string(),
                ],
            )
        } else {
            format!("{active_now} / {active_limit}")
        };
        let active_fraction = active_now as f32 / active_limit.max(1) as f32;
        meters = meters.child(meter_row(
            t(lang, Words::CloudPodsActiveNow),
            active_value,
            Some(active_fraction),
            queued_now > 0 || usize::from(active_now) >= active_limit,
        ));
    }

    // Disk meter (gracefully omitted when legacy API omits disk fields)
    if let (Some(disk_gb), Some(free_mb)) = (pod.disk_gb, pod.disk_free_mb) {
        let total_mb = u32::from(disk_gb).saturating_mul(1024).max(1);
        let used_mb = total_mb.saturating_sub(free_mb);
        let used_gb = format_disk_gb(used_mb);
        let disk_value = fill(
            t(lang, Words::CloudPodsDiskUsedSummary),
            &[
                used_gb.trim_end_matches(" GB"),
                &disk_gb.to_string(),
                &format_disk_gb(free_mb),
            ],
        );
        meters = meters.child(meter_row(
            t(lang, Words::CloudPodsDiskUsed),
            disk_value,
            Some(used_mb as f32 / total_mb as f32),
            pod_low_disk(pod),
        ));
    } else if let Some(free_mb) = pod.disk_free_mb {
        meters = meters.child(meter_row(
            t(lang, Words::CloudPodsDiskUsed),
            fill(
                t(lang, Words::CloudPodsDiskFree),
                &[&format_disk_gb(free_mb)],
            ),
            None,
            pod_low_disk(pod),
        ));
    }

    let mut column = col("Capacity & Schedules column").gap(Space::S3);
    if let Some(draft) = rename.filter(|d| d.pod_id == pod.id) {
        let field_key = Control::RenameField.key();
        let focused = cx.focused == Some(field_key);
        let placeholder = t(lang, Words::CloudPodsRenamePlaceholder);
        let mut style = InputStyle::form(focused).caret_shown(caret_on && !draft.saving);
        if draft.error.is_some() {
            style = style.invalid();
        }
        controls.push(Control::RenameField);
        let field = leaf(
            "Pod rename input",
            TextInputLeaf {
                input: draft.input.clone(),
                style,
                focused: focused && !draft.saving,
                placeholder: placeholder.to_owned(),
                height: 34.,
            },
        )
        .semantic()
        .id(field_key)
        .hit()
        .focusable()
        .disabled(draft.saving)
        .semantics(Role::TextInput)
        .name_text(placeholder);

        let save_label = t(
            lang,
            if draft.saving {
                Words::CloudPodsRenameSaving
            } else {
                Words::CloudPodsRenameSave
            },
        )
        .to_owned();
        let mut rename_card = col("Pod rename form")
            .bg(Surface::Raised)
            .radius(Radius::L)
            .pad(Space::S3)
            .gap(Space::S2)
            .child(
                text(t(lang, Words::CloudPodsRenameAction))
                    .role(roles::META)
                    .ink(Ink::Secondary)
                    .weight(FontWeight::SemiBold),
            )
            .child(field)
            .child(
                row("Pod rename actions")
                    .gap(Space::S2)
                    .child(button(
                        engine,
                        Control::SubmitRename,
                        save_label,
                        ActionStyle::Primary,
                        controls,
                        cx,
                    ))
                    .child(button(
                        engine,
                        Control::CancelRename,
                        t(lang, Words::BotsDialogCancel).into(),
                        ActionStyle::Secondary,
                        controls,
                        cx,
                    )),
            );
        if let Some(err) = draft.error {
            rename_card =
                rename_card.child(text(t(lang, err)).role(roles::META).ink(Ink::Notice).wrap());
        }
        column = column.child(rename_card);
    } else {
        column = column.child(
            row("Capacity heading")
                .gap(Space::S2)
                .items_center()
                .child(
                    text(fill(t(lang, Words::CloudPodsCapacityTitle), &[&pod.name]))
                        .role(roles::POPOVER_HEADING)
                        .weight(FontWeight::SemiBold)
                        .fill()
                        .truncate(),
                )
                .child(button(
                    engine,
                    Control::StartRename(pod.id.clone()),
                    t(lang, Words::CloudPodsRenameAction).into(),
                    ActionStyle::Secondary,
                    controls,
                    cx,
                )),
        );
    }
    column = column.child(meters);

    if let Some(warning_fp) = state.snapshot.active_warning(pod) {
        match warning_fp.kind {
            WarningKind::Overlap { .. } => {
                if let Some(warning) = state.snapshot.overlaps.get(&pod.id) {
                    let count_s = warning.routines.len().to_string();
                    let limit_s = warning.active_limit.to_string();
                    let warn_card = col("Routine overlap warning")
                        .bg(Surface::Chip)
                        .radius(Radius::L)
                        .pad(Space::S3)
                        .gap(Space::S2)
                        .child(
                            row("Overlap warning title")
                                .gap(Space::S1_5)
                                .items_center()
                                .child(
                                    icon(icons::WARNING, IconSize::M)
                                        .decorative()
                                        .ink(Ink::Notice),
                                )
                                .child(
                                    text(fill(
                                        t(lang, Words::CloudPodsNotEnoughCapacityAt),
                                        &[&warning.time_label],
                                    ))
                                    .role(roles::ROW)
                                    .weight(FontWeight::SemiBold)
                                    .ink(Ink::Notice)
                                    .wrap(),
                                ),
                        )
                        .child(
                            text(fill(
                                t(lang, Words::CloudPodsOverlapBody),
                                &[
                                    &count_s,
                                    &pod.name,
                                    &warning.time_label,
                                    &pod.name,
                                    &limit_s,
                                ],
                            ))
                            .role(roles::META)
                            .ink(Ink::Notice)
                            .wrap(),
                        )
                        .child(
                            col("Overlap warning actions")
                                .gap(Space::S1_5)
                                .child(
                                    row("Overlap warning primary actions")
                                        .gap(Space::S2)
                                        .child(button(
                                            engine,
                                            Control::UpgradePod(pod.id.clone()),
                                            t(lang, Words::CloudPodsUpgradePod).into(),
                                            ActionStyle::Primary,
                                            controls,
                                            cx,
                                        ))
                                        .child(button(
                                            engine,
                                            Control::AddPod,
                                            format!("+ {}", t(lang, Words::CloudPodsAddPod)),
                                            ActionStyle::Secondary,
                                            controls,
                                            cx,
                                        )),
                                )
                                .child(row("Overlap warning dismiss").child(button(
                                    engine,
                                    Control::DismissWarning(warning_fp),
                                    t(lang, Words::CloudPodsDismissWarning).into(),
                                    ActionStyle::Secondary,
                                    controls,
                                    cx,
                                ))),
                        );
                    column = column.child(warn_card);

                    let mut list = col("Overlapping routines list").gap(Space::S1_5).child(
                        text(
                            fill(
                                t(lang, Words::CloudPodsOverlappingAt),
                                &[&warning.time_label, &count_s],
                            )
                            .to_uppercase(),
                        )
                        .role(roles::META)
                        .ink(Ink::Secondary)
                        .weight(FontWeight::SemiBold),
                    );
                    for item in warning.routines.iter().take(6) {
                        let status = match &item.wait_label {
                            None => text(t(lang, Words::CloudPodsRunsFirst))
                                .role(roles::META)
                                .ink(Ink::Secondary),
                            Some(wait) => {
                                text(fill(t(lang, Words::CloudPodsQueuesApprox), &[wait]))
                                    .role(roles::META)
                                    .ink(Ink::Notice)
                            }
                        };
                        list = list.child(
                            row("Overlapping routine row")
                                .gap(Space::S2)
                                .items_center()
                                .child(
                                    text(format!("{} · {}", item.bot_name, item.routine_name))
                                        .role(roles::ROW)
                                        .fill()
                                        .truncate(),
                                )
                                .child(status),
                        );
                    }
                    if warning.routines.len() > 6 {
                        let more = warning.routines.len() - 6;
                        list = list.child(
                            text(fill(
                                t(lang, Words::CloudPodsMoreOverlapsAt),
                                &[&more.to_string(), &warning.time_label],
                            ))
                            .role(roles::META)
                            .ink(Ink::Secondary),
                        );
                    }
                    column = column.child(list);
                }
            }
            WarningKind::LowDisk { .. } | WarningKind::Full { .. } => {
                let (title_text, body_text) =
                    if matches!(warning_fp.kind, WarningKind::LowDisk { .. }) {
                        let free = format_disk_gb(pod.disk_free_mb.unwrap_or(0));
                        (
                            fill(t(lang, Words::CloudPodsLowDiskWarning), &[&pod.name]),
                            fill(t(lang, Words::CloudPodsLowDiskBody), &[&pod.name, &free]),
                        )
                    } else {
                        let limit = pod.hosted_limit.unwrap_or(hosted);
                        (
                            fill(t(lang, Words::CloudPodsPodFullWarning), &[&pod.name]),
                            fill(
                                t(lang, Words::CloudPodsPodFullBody),
                                &[&pod.name, &hosted.to_string(), &limit.to_string()],
                            ),
                        )
                    };
                let full_card = col("Pod full warning")
                    .bg(Surface::Chip)
                    .radius(Radius::L)
                    .pad(Space::S3)
                    .gap(Space::S2)
                    .child(
                        row("Full warning title")
                            .gap(Space::S1_5)
                            .items_center()
                            .child(
                                icon(icons::WARNING, IconSize::M)
                                    .decorative()
                                    .ink(Ink::Notice),
                            )
                            .child(
                                text(title_text)
                                    .role(roles::ROW)
                                    .weight(FontWeight::SemiBold)
                                    .ink(Ink::Notice)
                                    .wrap(),
                            ),
                    )
                    .child(text(body_text).role(roles::META).ink(Ink::Notice).wrap())
                    .child(
                        col("Full warning actions")
                            .gap(Space::S1_5)
                            .child(
                                row("Full warning primary actions")
                                    .gap(Space::S2)
                                    .child(button(
                                        engine,
                                        Control::UpgradePod(pod.id.clone()),
                                        t(lang, Words::CloudPodsUpgradePod).into(),
                                        ActionStyle::Primary,
                                        controls,
                                        cx,
                                    ))
                                    .child(button(
                                        engine,
                                        Control::AddPod,
                                        format!("+ {}", t(lang, Words::CloudPodsAddPod)),
                                        ActionStyle::Secondary,
                                        controls,
                                        cx,
                                    )),
                            )
                            .child(row("Full warning dismiss").child(button(
                                engine,
                                Control::DismissWarning(warning_fp),
                                t(lang, Words::CloudPodsDismissWarning).into(),
                                ActionStyle::Secondary,
                                controls,
                                cx,
                            ))),
                    );
                column = column.child(full_card);
            }
        }
    }

    column
}

fn meter_row(label: &str, value: String, fraction: Option<f32>, warning: bool) -> El {
    let mut item = col("Usage meter").gap(Space::S1).child(
        row("Meter header")
            .items_center()
            .child(text(label).role(roles::META).ink(Ink::Secondary).fill())
            .child(
                text(value)
                    .role(roles::META)
                    .weight(FontWeight::SemiBold)
                    .ink(if warning { Ink::Notice } else { Ink::Primary }),
            ),
    );
    if let Some(f) = fraction {
        item = item.child(
            leaf(
                "Meter bar",
                MeterBar {
                    fraction: f,
                    warning,
                },
            )
            .decorative(),
        );
    }
    item
}
