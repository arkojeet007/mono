// SPDX-License-Identifier: MPL-2.0
//! Window chrome, hit testing and keyboard ownership. The three child
//! surfaces share their existing drawing, focus stops and input handlers.
use super::super::panes;
use super::*;
use koru_ai_ui::DictationPress;
use koru_draw::{
    ImageCache, scene,
    theme::{Space, roles},
};
use koru_ui::caption;
use koru_workspace::Workspace;
use koru_workspace_host::{
    FloatingRail, FloatingWindow, ImeTarget, ImeTargetId, Settings,
    accessibility::{CaptionGeometry, ControlPart, Occurrence, SemanticNode, ViewSlot, WindowSlot},
};
use vello::{Scene, kurbo::Affine};
use winit::{
    event::{Ime, MouseScrollDelta},
    keyboard::{Key, ModifiersState, NamedKey},
    window::CursorIcon,
};

const CAPTION: theme::Metric = theme::Metric::new("CAPTION_H", theme::CAPTION_H);
const BUTTONS: theme::Metric = theme::Metric::new("caption buttons", theme::CAPTION_BTN * 3.);

const LIST_MIN: f32 = 224.;
const AVATAR_RAIL: f32 =
    crate::bots::faces::RAIL_TILE.value + 2. * Space::S1.px(theme::Profile::Desktop);
const SPLIT_AT: f32 = 600.;
const DOCK_AT: f32 = 800.;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    List,
    Details,
}

impl Side {
    fn on_left(self) -> bool {
        (self == Side::List) != crate::format::lang().is_rtl()
    }
}

#[derive(Clone, Copy)]
struct Resize {
    side: Side,
    start_x: f32,
    width: f32,
    prior_rail: FloatingRail,
}

#[derive(Default)]
pub(super) struct Columns {
    rail: FloatingRail,
    details: Option<f32>,
    drag: Option<Resize>,
    window: std::sync::Weak<winit::window::Window>,
    wide: bool,
    pub(super) adopted_for: Option<FloatingWindow>,
    pub(super) select_on_widen: bool,
}

// Match the desktop width at common Windows scales. Leave enough logical
// room for the compact header and composer at high DPI or large UI zoom.
pub(super) fn fits_columns(width: f32, scale: f32) -> bool {
    width * scale >= SPLIT_AT && width >= LIST_MIN + 256.
}

impl Chats {
    // Keep the same SmallChatView alive across both breakpoints, including
    // its draft, scroll position and open context tab.
    pub(super) fn split_chat(&self) -> bool {
        self.compact && self.columns.wide && self.scope.is_some()
    }

    pub(super) fn rail_hidden(&self) -> bool {
        self.split_chat() && matches!(self.columns.rail, FloatingRail::Hidden { .. })
    }

    fn floating_key(&self) -> Option<FloatingWindow> {
        if !self.compact {
            return None;
        }
        if let Some(item) = self.companion_item() {
            return Some(item);
        }
        let scope = self.scope?;
        Some(FloatingWindow::Workspace(
            koru_core::WorkspaceId::from_uuid(scope.workspace.as_uuid()),
        ))
    }

    pub(super) fn hide_rail(&mut self) -> bool {
        if !self.split_chat() || self.rail_hidden() {
            return false;
        }
        let (restore_compact, expanded_width) = match self.columns.rail {
            FloatingRail::Compact => (true, None),
            FloatingRail::Expanded(w) => (false, w),
            FloatingRail::Hidden { .. } => return false,
        };
        self.columns.rail = FloatingRail::Hidden {
            restore_compact,
            expanded_width,
        };
        self.columns.drag = None;
        if self.capture == Some(Focus::List) {
            self.capture = None;
        }
        self.roster.clear_hover();
        self.roster.clear_focus();
        self.list_tip.clear();
        if self.focus == Focus::List {
            self.focus_on(Focus::Chat);
        }
        self.layout();
        true
    }

    pub(super) fn show_rail(&mut self) -> bool {
        let FloatingRail::Hidden {
            restore_compact,
            expanded_width,
        } = self.columns.rail
        else {
            return false;
        };
        self.columns.rail = if restore_compact {
            FloatingRail::Compact
        } else {
            FloatingRail::Expanded(expanded_width)
        };
        if self.compact_focus == Some(compact::Button::ShowRail) {
            self.compact_focus = None;
        }
        self.list_tip.clear();
        self.layout();
        if self.focus == Focus::Chat
            && let Some(s) = self.small_mut().filter(|s| !s.view.showing_card())
        {
            s.view.focus_composer();
        }
        true
    }

    pub(super) fn toggle_rail(&mut self) -> bool {
        if !self.split_chat() {
            return false;
        }
        if self.rail_hidden() {
            self.show_rail()
        } else {
            self.hide_rail()
        }
    }

    pub(super) fn expand_avatar_rail(&mut self) {
        if matches!(
            self.columns.rail,
            FloatingRail::Compact | FloatingRail::Hidden { .. }
        ) {
            self.columns.rail = FloatingRail::Expanded(None);
        }
    }

    pub(super) fn header_height(&self, normal: theme::Metric) -> theme::Metric {
        if self.split_chat() && self.columns.rail == FloatingRail::Compact {
            crate::bots::faces::RAIL_TILE
        } else {
            normal
        }
    }

    fn docked(&self) -> bool {
        self.section.is_some()
            && if self.compact {
                self.split_chat() && self.viewport.0 >= DOCK_AT
            } else {
                self.viewport.0 >= theme::CONTEXT_W + 760.
            }
    }

    fn column_widths(&self) -> (f32, f32) {
        let available = self.viewport.0 - theme::CONTENT_MIN_W;
        let reserve = if self.docked() { theme::CONTEXT_W } else { 0. };
        let list = match self.columns.rail {
            FloatingRail::Hidden { .. } if self.compact => 0.,
            FloatingRail::Compact => AVATAR_RAIL,
            FloatingRail::Expanded(width)
            | FloatingRail::Hidden {
                expanded_width: width,
                ..
            } => width
                .map(|w| w.clamp(LIST_MIN, theme::SIDEBAR_MAX_W))
                .unwrap_or_else(|| (self.viewport.0 * 0.26).clamp(LIST_MIN, 328.))
                .min((available - reserve).max(LIST_MIN)),
        };
        let details = self
            .columns
            .details
            .unwrap_or(theme::CONTEXT_W)
            .min((available - list).max(theme::CONTEXT_W));
        (list, details)
    }

    fn divider(&self, side: Side) -> Option<Rect> {
        if self.compact && !self.split_chat() {
            return None;
        }
        let r = match side {
            Side::List if self.list.w > 0. => self.list,
            Side::List => return None,
            Side::Details if self.docked() => self.panel.area,
            Side::Details => return None,
        };
        let x = if side.on_left() { r.x + r.w } else { r.x };
        // The docked panel leaves its caption clear for the window buttons.
        // Its separator and grip still span the same height as the list.
        let top = if self.list.w > 0. {
            self.list.y
        } else {
            self.body.y
        };
        Some(Rect::new(x, top, panes::DIVIDER_W, r.y + r.h - top))
    }

    fn divider_at(&self, x: f32, y: f32) -> Option<Side> {
        if self.panel.floating || self.menu.is_some() || self.capture.is_some() {
            return None;
        }
        [Side::List, Side::Details].into_iter().find(|&side| {
            self.divider(side)
                .is_some_and(|r| panes::divider_grip(r, panes::SplitAxis::Vertical).contains(x, y))
        })
    }

    fn resize_column(&mut self, drag: Resize, x: f32) -> bool {
        let delta = if drag.side.on_left() {
            x - drag.start_x
        } else {
            drag.start_x - x
        };
        let available = self.viewport.0 - theme::CONTENT_MIN_W;
        let proposed = drag.width + delta;
        match drag.side {
            Side::List => {
                let other = if self.docked() { self.panel.area.w } else { 0. };
                let max = theme::SIDEBAR_MAX_W.min(available - other).max(LIST_MIN);
                let next = if self.compact && proposed < AVATAR_RAIL / 2. {
                    let (restore_compact, expanded_width) = match drag.prior_rail {
                        FloatingRail::Compact => (true, None),
                        FloatingRail::Expanded(w) => (false, w),
                        FloatingRail::Hidden {
                            restore_compact,
                            expanded_width,
                        } => (restore_compact, expanded_width),
                    };
                    FloatingRail::Hidden {
                        restore_compact,
                        expanded_width,
                    }
                } else if proposed < (LIST_MIN + AVATAR_RAIL) / 2. {
                    FloatingRail::Compact
                } else {
                    FloatingRail::Expanded(Some(proposed.clamp(LIST_MIN, max)))
                };
                if next == self.columns.rail {
                    return false;
                }
                self.columns.rail = next;
            }
            Side::Details => {
                let max = theme::CONTEXT_MAX_W
                    .min(available - self.list.w)
                    .max(theme::CONTEXT_W);
                let next = proposed.clamp(theme::CONTEXT_W, max);
                if next == self.panel.area.w {
                    return false;
                }
                self.columns.details = Some(next);
            }
        }
        self.layout();
        true
    }

    fn draw_dividers(&self, scene: &mut Scene, root: Affine) {
        let hot = self
            .columns
            .drag
            .map(|d| d.side)
            .or_else(|| self.divider_at(self.pointer.0, self.pointer.1));
        for side in [Side::List, Side::Details] {
            let Some(r) = self.divider(side) else {
                continue;
            };
            let bounds = scene::rect(r.x, r.y, r.w, r.h);
            let _scope =
                koru_draw::inspect::scope("Chat divider", "separator", root, bounds, |_| {});
            let color = if hot == Some(side) {
                theme::p().accent
            } else {
                theme::p().panel_border
            };
            scene::fill(scene, root, color, &bounds);
        }
    }

    // The native traffic lights or a right-hand list need their own lane.
    // A temporary voice notice also owns the full caption while visible.
    pub(super) fn shared_caption(&self) -> bool {
        !self.compact
            && !cfg!(target_os = "macos")
            && !crate::format::lang().is_rtl()
            && self.voice.notice.is_none()
    }

    // The same measured Bots heading is a drag handle in both windows.
    // Let its buttons keep their full hit areas, including their padding.
    fn list_header_drag_at(&self, x: f32, y: f32) -> bool {
        self.roster
            .with_input_frame(self.list, self.list.y, |_, frame| {
                frame
                    .rect_of("Chats header")
                    .is_some_and(|r| r.contains(x, y))
                    && frame.hit_at(x, y).is_none()
            })
    }

    pub(super) fn caption_at(&self, x: f32, y: f32) -> bool {
        if self.search.is_some() {
            return false;
        }
        let header = self.header();
        if self.compact || !header.contains(x, y) || self.context_at(x, y) {
            return false;
        }
        if !self.shared_caption() || caption::direct_hit(header, x, y).is_some() {
            return true;
        }
        if self.panel.floating && self.panel.area.contains(x, y) {
            return false;
        }
        if self.list.contains(x, y) {
            return self.list_header_drag_at(x, y);
        }
        if self.room_button().is_some_and(|r| r.contains(x, y)) {
            return false;
        }
        if let Some(bot) = self
            .active
            .and_then(|id| self.visits.get(&id))
            .and_then(Visit::bot)
        {
            return bot
                .with_frame(|_, frame| frame.hit_at(x - self.body.x, y - self.body.y).is_none());
        }
        true
    }
    pub(super) fn context_button(&self) -> Option<Rect> {
        if self.compact {
            return None;
        }
        self.visits.get(&self.active?)?.bot()?;
        let first = caption::direct_controls(self.header())[0].rect;
        Some(Rect::new(
            first.x - theme::CAPTION_CONTROL_W,
            first.y,
            theme::CAPTION_CONTROL_W,
            first.h,
        ))
    }
    fn context_at(&self, x: f32, y: f32) -> bool {
        self.context_button().is_some_and(|r| r.contains(x, y))
    }
    pub(super) fn toggle_details(&mut self) -> bool {
        if self.active_bot().is_none() && self.section.is_none() {
            return false;
        }
        self.set_section(self.section.is_none().then_some(Section::BotActivity));
        self.layout();
        true
    }
    fn header(&self) -> Rect {
        if self.split_chat() && self.in_queue {
            return self
                .chrome
                .as_ref()
                .and_then(|(_, f)| f.rect_of("Compact toolbar"))
                .unwrap_or(Rect::new(0., 0., 0., 0.));
        }
        let height = if self.compact {
            if !self.buttons().is_empty() {
                compact::HEIGHT.value
            } else {
                0.
            }
        } else {
            theme::CAPTION_H
        };
        Rect::new(0., 0., self.viewport.0, height)
    }
    pub(super) fn room_label(&self) -> Option<(String, String)> {
        let r = self.current_room()?;
        let l = crate::format::lang();
        let title = if r.title.trim().is_empty() {
            t(l, Words::QueueRoom).into()
        } else {
            r.title.clone()
        };
        let members = r
            .room
            .participants
            .iter()
            .filter(|p| !p.deleted)
            .map(|p| {
                if r.room.lead_bot == Some(p.bot_id) {
                    format!("{} ({})", p.name, t(l, Words::RoomPaneLead))
                } else {
                    p.name.clone()
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        Some((title, members))
    }
    pub(super) fn room_button(&self) -> Option<Rect> {
        let id = self.current_room()?.thread;
        Some(
            self.chrome
                .as_ref()?
                .1
                .node(el::Key::model(id.as_u128(), "room-chip"))?
                .rect,
        )
    }
    pub(super) fn focus_chip(&mut self) {
        self.focus_on(Focus::Chat);
        self.room_chip = true;
        self.layout();
    }
    fn shell(&self) -> el::El {
        if self.compact && !self.split_chat() {
            return self.compact_shell();
        }
        let lang = crate::format::lang();
        let shared = self.shared_caption();
        let mut window = el::col("Chats window");
        if !shared && !self.compact {
            let mut header = el::row("Chats caption")
                .h(CAPTION)
                .pad_start(Space::S4)
                .items_center();
            if cfg!(target_os = "macos") {
                header = header.child(el::row("Traffic lights").w(theme::Metric::new(
                    "traffic lights",
                    koru_window::traffic_lights::LANE_W,
                )));
            }
            if let Some((notice, _)) = self.voice.notice {
                header = header.child(el::text(t(lang, notice)).role(roles::ROW).truncate().fill());
            } else {
                header = header.child(el::spacer());
            }
            if self.context_button().is_some() {
                header = header.child(el::row("Chat context control").w(theme::Metric::new(
                    "CAPTION_CONTROL_W",
                    theme::CAPTION_CONTROL_W,
                )));
            }
            window = window.child(header.child(el::row("Window buttons").w(BUTTONS)));
        }
        let (list_w, details_w) = self.column_widths();
        let show_list = list_w > 0.;
        let list =
            show_list.then(|| el::col("Chats list").w(theme::Metric::new("Chats width", list_w)));
        let mut body = el::col("Chat column").fill();
        if shared && self.active.is_none() {
            body = body.child(el::row("Window controls").h(CAPTION));
        }
        if !self.compact
            && let Some(room) = self.current_room()
            && let Some((title, members)) = self.room_label()
        {
            let label = format!("{} · {title} · {members}", t(lang, Words::QueueRoom));
            let avatar = koru_chats_ui::inbox::RoomAvatar::new(room, 24)
                .map(|faces| el::leaf("Room faces", faces).decorative())
                .unwrap_or_else(|| {
                    el::icon(koru_draw::icons::CHATS_CIRCLE, theme::IconSize::M).decorative()
                });
            let chip = koru_chats_ui::inbox::name_chip(
                el::Key::model(room.thread.as_u128(), "room-chip"),
                avatar,
                &title,
                label,
                self.menu.is_some(),
                lang.is_rtl(),
            );
            let names = el::text(members).role(roles::HINT).truncate().fill();
            let parts = if lang.is_rtl() {
                vec![names, chip]
            } else {
                vec![chip, names]
            };
            body = body.child(
                el::row("Room header")
                    .pad_x(Space::S3)
                    .pad_end(if shared {
                        Space::Px(BUTTONS.value)
                    } else {
                        Space::S3
                    })
                    .min_h(CAPTION)
                    .pad_y(Space::S1)
                    .items_center()
                    .gap(Space::S2)
                    .children(parts),
            );
        }
        let body = if self.compact && self.in_queue {
            self.compact_shell().fill()
        } else {
            body.child(el::col("Chats content").fill())
        };
        let mut panel = el::col("Chat details").fill();
        if shared {
            panel = el::col("Details column")
                .child(el::row("Window controls").h(CAPTION))
                .child(panel);
        }
        let panel = panel.w(theme::Metric::new("Chat details width", details_w));
        let mut row = el::row("Chats panes").fill();
        let docked = self.docked();
        if lang.is_rtl() {
            if docked {
                row = row.child(panel);
            }
            row = row.child(body);
            if let Some(list) = list {
                row = row.child(list);
            }
        } else {
            if let Some(list) = list {
                row = row.child(list);
            }
            row = row.child(body);
            if docked {
                row = row.child(panel);
            }
        }
        window.child(row)
    }

    pub(super) fn layout(&mut self) {
        if self.columns.drag.is_some_and(|d| match d.side {
            Side::List => self.compact && !self.split_chat(),
            Side::Details => !self.docked(),
        }) {
            self.columns.drag = None;
        }
        if self.compact
            && ((!self.split_chat() && !self.on_list()) || self.rail_hidden())
            && self.focus == Focus::List
        {
            let select = self.columns.select_on_widen;
            self.focus_on(Focus::Chat);
            self.columns.select_on_widen = select;
        }
        self.roster.set_compact(self.compact && !self.split_chat());
        let tree = self.shell();
        let bounds = Rect::new(0., 0., self.viewport.0, self.viewport.1);
        let focused = self
            .current_room()
            .filter(|_| self.room_chip)
            .map(|room| el::Key::model(room.thread.as_u128(), "room-chip"));
        let filter = compact::Button::Unread;
        let hot = self
            .button_bounds(filter)
            .filter(|r| r.contains(self.pointer.0, self.pointer.1));
        let frame = tree.layout(
            &mut self.engine,
            &mut self.cache,
            bounds,
            el::FrameCx::root().with_interaction(el::Interaction {
                focused: focused.or_else(|| self.compact_focus.map(compact::Button::key)),
                pressed: None,
                hot: hot.map(|_| filter.key()),
            }),
        );
        let empty = Rect::new(0., 0., 0., 0.);
        self.list = frame.rect_of("Chats list").unwrap_or(empty);
        self.body = frame.rect_of("Chats content").unwrap_or(empty);
        let list_header = self
            .split_chat()
            .then(|| self.header_height(koru_ai_ui::small_chat::HEIGHT));
        let show_rail = self.rail_hidden();
        if let Some(chat) = self.small_mut() {
            chat.view.set_list_header(list_header);
            chat.view.set_show_rail(show_rail);
        }
        let body = self.body;
        let shares = self.shared_caption() && frame.rect_of("Chat details").is_none();
        if let Some(bot) = self.active_bot() {
            bot.caption_buttons = shares;
        }
        if let Some(view) = self.body_view_mut() {
            view.set_viewport(body.w, body.h);
        }
        if self.section.is_some() {
            let docked = frame.rect_of("Chat details");
            self.panel.floating = docked.is_none();
            if docked.is_some() {
                self.panel_entered = None;
            }
            self.panel.area = docked.unwrap_or_else(|| {
                let inset = theme::NAV_PAD;
                let w = theme::CONTEXT_W.min((body.w - 2. * inset).max(0.));
                let x = if crate::format::lang().is_rtl() {
                    body.x + inset
                } else {
                    body.x + body.w - w - inset
                };
                let y = if self.compact {
                    body.y + self.header_height(koru_ai_ui::small_chat::HEIGHT).value + inset
                } else if self.shared_caption() {
                    body.y.max(CAPTION.value) + inset
                } else {
                    body.y + inset
                };
                Rect::new(x, y, w, (body.y + body.h - inset - y).max(0.))
            });
            self.sync_panel();
            if self.panel.floating {
                self.focus_on(Focus::Pane);
            }
        }
        self.chrome = Some((tree, frame));
    }

    pub(super) fn focus_on(&mut self, focus: Focus) {
        // An explicit visit to Inbox wins over a late default selection.
        if focus == Focus::Chat && self.in_queue {
            self.columns.select_on_widen = false;
        }
        if std::mem::take(&mut self.room_chip) {
            self.layout();
        }
        self.focus = focus;
        if focus == Focus::List {
            if self.roster.focus().is_none() {
                self.roster.focus_first();
            }
        } else {
            self.roster.clear_focus();
        }
        if focus == Focus::Pane {
            if self.panel.focus.is_none() {
                self.panel.focus_first();
            }
        } else {
            self.panel.focus = None;
        }
        let focused = self.focused && focus == Focus::Chat;
        if let Some(chat) = self
            .active
            .and_then(|id| self.visits.get_mut(&id))
            .and_then(Visit::conversation_mut)
        {
            chat.set_window_focused(focused);
        } else if let Some(queue) = self.queue.as_mut() {
            queue.set_window_focused(focused);
        }
    }

    fn cycle(&mut self, reverse: bool) -> bool {
        if self.compact && !self.split_chat() {
            self.compact_focus = if reverse {
                self.buttons().last()
            } else {
                self.buttons().first()
            }
            .copied();
            return true;
        }
        if self.panel.floating {
            return true;
        }
        if self.rail_hidden() {
            if self.section.is_some() {
                let next = if self.focus == Focus::Pane {
                    Focus::Chat
                } else {
                    Focus::Pane
                };
                self.focus_on(next);
            }
            return true;
        }
        let next = match (self.focus, reverse, self.section.is_some()) {
            (Focus::List, true, true) | (Focus::Chat, false, true) => Focus::Pane,
            (Focus::List, ..) | (Focus::Pane, true, _) => Focus::Chat,
            _ => Focus::List,
        };
        if !self.compact && next == Focus::Chat && self.current_room().is_some() {
            self.focus_chip();
            return true;
        }
        self.focus_on(next);
        if !self.compact
            && next == Focus::Chat
            && let Some(view) = self.active_bot()
        {
            view.focus_header();
        }
        true
    }
    fn region(&self, x: f32, y: f32) -> Focus {
        if self.section.is_some() && self.panel.area.contains(x, y) {
            Focus::Pane
        } else if self.list.w > 0. && self.list.contains(x, y) {
            Focus::List
        } else {
            Focus::Chat
        }
    }

    fn key_in(
        &mut self,
        ws: &mut WorkspaceDoc,
        key: &Key,
        text: Option<&str>,
        mods: ModifiersState,
    ) -> bool {
        if let Some(dialog) = self.creation.dialog_mut() {
            let outcome = dialog.key(key, text, mods);
            self.settle_creation(outcome);
            return true;
        }
        if let Some(form) = self.roster.room_form_mut() {
            return form.key(&mut self.engine, key, text, mods);
        }
        if let Some(dialog) = self.voice.consent.as_mut() {
            let answer = dialog.key(key);
            return self.consent(answer);
        }
        if let Some(m) = self.menu.as_mut() {
            let enabled = vec![true; m.popup.items().len()];
            match key {
                Key::Named(NamedKey::ArrowUp) => m.popup.step(&enabled, -1),
                Key::Named(NamedKey::ArrowDown) => m.popup.step(&enabled, 1),
                Key::Named(NamedKey::Enter | NamedKey::Space) => {
                    let i = m.popup.hover;
                    return self.choose(i);
                }
                Key::Named(NamedKey::ArrowRight) => {
                    let i = m.popup.hover;
                    if i.is_some_and(|i| self.choose_routine_pencil(i)) {
                        return true;
                    }
                    self.open_filter_choices();
                }
                Key::Named(NamedKey::ArrowLeft | NamedKey::Escape) if m.parent.is_some() => {
                    if let Some(parent) = m.parent.take() {
                        m.popup = parent;
                    }
                }
                Key::Named(NamedKey::Escape) => self.menu = None,
                _ => {}
            }
            return true;
        }
        if self.search.is_some() {
            return self.search_key(key, text, mods);
        }
        let chord = crate::mainview::keys::resolve(key, text, mods);
        if chord == Some(crate::mainview::keys::Chord::Search) {
            return self.open_search();
        }
        if chord == Some(crate::mainview::keys::Chord::ToggleContext) && self.toggle_details() {
            return true;
        }
        if chord == Some(crate::mainview::keys::Chord::ToggleSidebar) && self.toggle_rail() {
            return true;
        }
        if chord == Some(crate::mainview::keys::Chord::CloseTab) {
            if self.compact {
                return self.close_compact();
            }
            self.outgoing = Some(WindowRequest::Close);
            return true;
        }
        if self.compact {
            if self.split_chat()
                && (!self.rail_hidden() || self.section.is_some())
                && matches!(key, Key::Named(NamedKey::F6))
            {
                return self.cycle(mods.shift_key());
            }
            if self.compact_key(key, mods) {
                return true;
            }
            if self.small().is_some() && self.focus == Focus::Chat {
                return self
                    .body_view_mut()
                    .is_some_and(|v| v.key(ws, key, text, mods));
            }
        }
        if matches!(key, Key::Named(NamedKey::F6)) {
            return self.cycle(mods.shift_key());
        }
        if matches!(key, Key::Named(NamedKey::ContextMenu))
            || matches!(key, Key::Named(NamedKey::F10)) && mods.shift_key()
        {
            return match self.focus {
                Focus::List => self.roster.keyboard_menu(self.list, self.list.y),
                _ => {
                    self.current_menu((self.body.x + theme::NAV_PAD, self.body.y + theme::NAV_PAD))
                }
            };
        }
        let escape = matches!(key, Key::Named(NamedKey::Escape));
        if self.room_chip {
            if matches!(key, Key::Named(NamedKey::Enter | NamedKey::Space))
                && let Some(rect) = self.room_button()
            {
                return self.current_menu((rect.x, rect.y + rect.h));
            }
            self.focus_on(Focus::Chat);
            if escape || matches!(key, Key::Named(NamedKey::Tab)) {
                return true;
            }
        }
        match self.focus {
            Focus::List => {
                if self.roster.search_key(&mut self.engine, key, text, mods) {
                    return true;
                }
                if matches!(key, Key::Named(NamedKey::Tab)) {
                    return self.cycle(mods.shift_key());
                }
                if escape {
                    if self.roster.clear_multi_selection() {
                        return true;
                    }
                    if self.compact {
                        return self.close_compact();
                    }
                    self.focus_on(Focus::Chat);
                    return true;
                }
                roster::Press::of(key).is_some_and(|p| self.roster.key(p))
            }
            Focus::Pane => {
                if self.panel.search_key(key, text, mods) {
                    return true;
                }
                if escape {
                    return self.pane_action(library::Action::Escape);
                }
                match self.panel.key(key, mods) {
                    Some(Some(a)) => self.pane_action(a),
                    _ => true,
                }
            }
            Focus::Chat => {
                if (mods.control_key() || mods.super_key())
                    && matches!(key,Key::Character(c) if c.eq_ignore_ascii_case("f"))
                    && self.find_chat()
                {
                    return true;
                }
                if self
                    .body_view_mut()
                    .is_some_and(|v| v.key(ws, key, text, mods))
                {
                    return true;
                }
                if escape && self.in_queue {
                    return self.back_to_list();
                }
                if escape && self.section.is_some() {
                    return self.pane_action(library::Action::Escape);
                }
                if escape && self.return_to_inbox() {
                    return true;
                }
                if matches!(key, Key::Named(NamedKey::Tab)) {
                    return self.cycle(mods.shift_key());
                }
                false
            }
        }
    }
    fn caption_press(&mut self, x: f32, y: f32) -> bool {
        self.outgoing = Some(match caption::direct_hit(self.header(), x, y) {
            Some(caption::Action::Close) => WindowRequest::Close,
            Some(caption::Action::Minimise) => WindowRequest::Minimise,
            Some(caption::Action::ToggleMaximise) => WindowRequest::ToggleMaximise,
            _ => WindowRequest::Drag,
        });
        true
    }
}

impl View for Chats {
    #[cfg(windows)]
    fn attach_surface_host(&mut self, host: koru_workspace_host::native_surface::SurfaceHost) {
        if self.compact {
            self.columns.window = std::sync::Arc::downgrade(host.window());
            self.set_viewport(self.viewport.0, self.viewport.1);
        } else if self.taskbar.is_none() {
            self.taskbar = crate::taskbar::bots::Identity::attach(host);
        }
    }
    fn window_family(&self) -> Option<&'static str> {
        (!self.compact).then_some("chats")
    }
    fn adopt_preferences(&mut self, settings: &Settings) {
        #[cfg(windows)]
        if let Some(taskbar) = &mut self.taskbar {
            let workspace = self
                .scope
                .map(|scope| koru_core::WorkspaceId::from_uuid(scope.workspace.as_uuid()));
            taskbar.choose(workspace.and_then(|id| settings.floating_avatars.get(&id).copied()));
        }
        if self.compact
            && self.scope.is_some()
            && let Some(key) = self.floating_key()
            && self.columns.adopted_for != Some(key)
        {
            self.columns.adopted_for = Some(key);
            let next = settings
                .floating_rails
                .get(&key)
                .copied()
                .unwrap_or_default();
            if self.columns.rail != next {
                self.columns.rail = next;
                if self.rail_hidden() && self.focus == Focus::List {
                    self.focus_on(Focus::Chat);
                }
                self.layout();
            }
        }
    }
    fn companion_item(&self) -> Option<koru_workspace_host::FloatingWindow> {
        let (scope, id) = self.item?;
        Some(koru_workspace_host::FloatingWindow::Item {
            workspace: (!self.profile_item)
                .then(|| koru_core::WorkspaceId::from_uuid(scope.workspace.as_uuid())),
            id,
        })
    }
    fn profile_item_home(&self, id: uuid::Uuid) -> Option<koru_core::WorkspaceId> {
        if self.scope.is_none() || !self.visible_after_restore() {
            return None;
        }
        self.roster.global_home(id)
    }
    fn set_profile_item(&mut self, home: Option<koru_core::WorkspaceId>) {
        self.profile_item = home.is_some();
        self.awaiting_item = None;
        if self.columns.adopted_for.is_some() {
            self.columns.adopted_for = self.floating_key();
        }
    }
    fn is_auxiliary(&self) -> bool {
        // A parked companion exists only for draft recovery and cannot
        // keep the process alive after the last ordinary window closes.
        self.item.is_some() && !self.visible_after_restore()
    }
    fn visible_after_restore(&self) -> bool {
        self.item
            .is_none_or(|(home, _)| self.item_ready && self.scope == Some(home))
    }
    fn sync_workspace_float(&mut self, enabled: bool, _: bool, _: bool) -> bool {
        let Some((home, _)) = self.item else {
            return false;
        };
        if self.profile_item {
            if !enabled && self.scope == Some(home) {
                self.awaiting_item = Some(home);
                return self.bind(None);
            }
            if enabled && self.awaiting_item == Some(home) {
                self.awaiting_item = None;
                self.bind(Some(home));
                // A workspace switch returns to the list. Only a new click
                // on a face opens a conversation in the new workspace.
                self.selected = None;
            }
        }
        let ready = enabled && self.scope == Some(home);
        std::mem::replace(&mut self.item_ready, ready) != ready
    }
    fn sync_floating_items(&mut self, ids: &[uuid::Uuid]) -> bool {
        if self.scope.is_none() || !self.roster.set_floating(ids) {
            return false;
        }
        self.list_tip.clear();
        self.refresh_small();
        true
    }
    fn request_close(&mut self) -> bool {
        if let Some(memory) = &self.inbox_memory {
            let place = self
                .scope
                .zip(self.queue.as_deref())
                .filter(|_| self.in_queue)
                .map(|(scope, queue)| (scope, queue.bookmark()));
            memory.0.set(place);
        }
        false
    }
    fn floating_companion(&self) -> bool {
        self.compact
    }
    fn preferred_window_size(&self) -> Option<((f32, f32), (f32, f32))> {
        if self.compact {
            return Some(koru_workspace_host::FLOATING_CHAT_SIZE);
        }
        Some(((1280., 760.), (720., 440.)))
    }
    fn take_wants_new_window(&mut self) -> Option<Box<dyn Any>> {
        if !self.compact
            && let Some(scope) = self.scope
            && crate::taskbar::take_bots()
        {
            // The host reuses the named peer even after the main window closes.
            return Some(Box::new(Open {
                scope,
                selected: None,
            }));
        }
        Some(Box::new(self.pop_out.take()?))
    }
    fn take_float_command(&mut self) -> Option<koru_workspace_host::FloatCommand> {
        use koru_workspace_host::{FloatCommand, ItemAction};
        if let Some(cmd) = self.roster.take_float() {
            return Some(cmd);
        }
        let cmd = self.compact_command.take()?;
        if let Some((home, id)) = self.item {
            if self.scope != Some(home) {
                return None;
            }
            let action = match cmd {
                FloatCommand::Dock => ItemAction::Dock,
                FloatCommand::CloseCompanion => ItemAction::Close,
                _ => return Some(cmd),
            };
            return Some(FloatCommand::Item {
                workspace: koru_core::WorkspaceId::from_uuid(home.workspace.as_uuid()),
                id,
                action,
            });
        }
        Some(cmd)
    }
    fn take_window_request(&mut self) -> Option<WindowRequest> {
        self.outgoing.take()
    }
    fn take_container_request(&mut self) -> Option<koru_workspace_host::ContainerRequest> {
        self.outbox.pop_front()
    }
    fn set_pinned(&mut self, pinned: bool) {
        self.pinned = pinned;
        if let Some(s) = self.small_mut() {
            s.view.set_window_pin(pinned);
        }
        if self.compact {
            self.list_tip.clear();
            self.layout();
        }
    }
    fn set_window_focused(&mut self, focused: bool) {
        self.focused = focused;
        if !focused {
            self.header_press = None;
            self.list_tip.clear();
            self.menu = None;
            self.capture = None;
            self.columns.drag = None;
        }
        self.focus_on(self.focus);
    }
    fn set_maximized(&mut self, maximized: bool) {
        self.maximized = maximized;
    }
    fn set_viewport(&mut self, w: f32, h: f32) {
        self.viewport = (w, h);
        if let Some(dialog) = self.creation.dialog_mut() {
            dialog.set_viewport(self.viewport);
        }
        if self.compact {
            let scale = self
                .columns
                .window
                .upgrade()
                .map_or(1., |win| win.scale_factor() as f32);
            let wide = fits_columns(w, scale);
            if wide != self.columns.wide {
                self.columns.wide = wide;
                self.columns.select_on_widen =
                    self.split_chat() && self.on_list() && self.item.is_none();
                self.select_wide_chat();
                self.fill_wide_pane();
            }
        }
        self.layout();
    }
    fn set_pane_context(
        &mut self,
        _: Vec<koru_core::ProfileSummary>,
        profile: koru_core::ProfileId,
        workspaces: Vec<koru_core::WorkspaceEntry>,
        current: Option<koru_core::WorkspaceId>,
    ) -> bool {
        let revision = crate::mainview::bot_workspace_names(profile, &workspaces);
        let renamed = self.workspace_names_revision != revision;
        self.workspace_names_revision = revision;
        let next = current.map(|workspace| Scope {
            owner: self.owner,
            profile: profile.as_uuid(),
            workspace: koru_store_core::ids::WorkspaceId::from_uuid(workspace.as_uuid()),
        });
        if self.profile_item
            && let Some((home, bot)) = self.item
        {
            let next = next.filter(|s| s.owner == home.owner && s.profile == home.profile);
            if let Some(scope) = next {
                self.item = Some((scope, bot));
            }
            if next != self.scope || next.is_none() {
                self.awaiting_item = next;
                return self.bind(None) || renamed;
            }
            return renamed;
        }
        let changed = self.bind(next.filter(|s| self.item.is_none_or(|(home, _)| home == *s)));
        if changed || renamed {
            self.creation.workspace_name = workspaces
                .iter()
                .find(|w| Some(w.id) == current && w.deleted_at.is_none())
                .map(|w| w.name.clone());
        }
        changed || renamed
    }
    fn set_account_state(&mut self, state: koru_agent_wire::AccountState) -> bool {
        let changed = self.owner != state.active_scope
            || self
                .account
                .as_ref()
                .is_some_and(|id| *id != state.active_account_id);
        self.account = Some(state.active_account_id);
        if !changed {
            return false;
        }
        let previous = self.scope;
        self.awaiting_item = None;
        self.bind(None);
        self.columns.rail = FloatingRail::default();
        self.parked.clear();
        self.sessions = Default::default();
        self.owner = state.active_scope;
        if let Some((scope, _)) = &mut self.item {
            scope.owner = self.owner;
        }
        self.bind(previous.map(|scope| Scope {
            owner: self.owner,
            ..scope
        }));
        true
    }
    fn reseat(&mut self, _: &WorkspaceDoc) {
        self.bind(None);
    }
    fn adopt(&mut self, _: &WorkspaceDoc) {}
    fn invalidate(&mut self) {
        if let Some(body) = self.body_view_mut() {
            body.invalidate();
        }
        self.layout();
    }
    fn capture(&self, settings: &mut Settings) {
        settings.chat_seen = super::super::chat_status::capture();
        settings.chat_replies = super::super::chat_status::capture_replies();
        if self.compact
            && self.scope.is_some()
            && let Some(key) = self.floating_key()
        {
            if self.columns.rail == FloatingRail::Expanded(None) {
                settings.floating_rails.remove(&key);
            } else {
                settings.floating_rails.insert(key, self.columns.rail);
            }
        }
    }
    fn window_shown(&mut self) {
        self.deadline = Some(Instant::now());
    }
    fn animating(&self) -> bool {
        self.panel_entered.is_some()
    }
    fn maintenance_deadline(&self) -> Option<Instant> {
        [
            self.deadline,
            self.roster.activity_deadline(),
            self.search.as_ref().and_then(search::Search::deadline),
            self.list_tip.maintenance_deadline(),
            self.creation.deadline(),
            self.body_view().and_then(|v| v.maintenance_deadline()),
        ]
        .into_iter()
        .flatten()
        .min()
    }
    fn maintain(&mut self, ws: &mut WorkspaceDoc, now: Instant) -> bool {
        #[cfg(windows)]
        if let Some(taskbar) = &mut self.taskbar {
            taskbar.receive_icon();
        }
        let mut changed = self.tick(ws, now) | self.list_tip.maintain(now);
        if self.voice.notice.is_some_and(|(_, at)| at <= now) {
            self.voice.notice = None;
            self.layout();
            changed = true;
        }
        changed
    }
    fn key(
        &mut self,
        ws: &mut WorkspaceDoc,
        key: &Key,
        text: Option<&str>,
        mods: ModifiersState,
    ) -> bool {
        self.list_tip.clear();
        let handled = self.key_in(ws, key, text, mods);
        self.requests() || handled
    }
    fn set_mods(&mut self, mods: ModifiersState) {
        if let Some(view) = self.body_view_mut() {
            view.set_mods(mods);
        }
    }
    fn ime_target(&self) -> Option<ImeTarget> {
        if let Some(search) = &self.search {
            return Some(search.ime_target());
        }
        if self.creation.visible() {
            return None;
        }
        if let Some(form) = self.roster.room_form() {
            return form.ime_target();
        }
        if self.focus != Focus::Chat
            || self.menu.is_some()
            || self.voice.consent.is_some()
            || self.compact_focus.is_some()
            || self.room_chip
        {
            return None;
        }
        let mut target = self.body_view()?.ime_target()?;
        if let Some(rect) = &mut target.cursor_area {
            rect.x += self.body.x;
            rect.y += self.body.y;
        }
        Some(target)
    }
    fn ime(&mut self, ws: &mut WorkspaceDoc, target: ImeTargetId, event: &Ime) -> bool {
        if let Some(search) = &mut self.search {
            return search.ime_target().id == target
                && search.ime(&mut self.engine, &self.roster, event);
        }
        if let Some(form) = self.roster.room_form_mut() {
            return form.ime(&mut self.engine, target, event);
        }
        self.ime_target().is_some_and(|t| t.id == target)
            && self
                .body_view_mut()
                .is_some_and(|v| v.ime(ws, target, event))
    }
    fn navigate_history(&mut self, _: &WorkspaceDoc, delta: i32) -> bool {
        if self.search.is_some() {
            return true;
        }
        if delta == 0 || self.voice.consent.is_some() || self.roster.room_form().is_some() {
            return false;
        }
        if !self.compact {
            if delta > 0 {
                return self.active.is_none() && self.go_forward();
            }
            if self.active.is_none() {
                return self.queue.as_mut().is_some_and(|q| q.back_in_inbox());
            }
            return self.return_to_inbox();
        }
        if delta > 0 {
            return self.go_forward();
        }
        self.list_tip.clear();
        if self.menu.take().is_some() {
            return true;
        }
        if self.panel.floating {
            if let (Some(id), Some(section)) = (self.active, self.section) {
                self.forward_path
                    .push(compact::Destination::Details(id, section));
            }
            return self.pane_action(library::Action::Escape);
        }
        let active = self.active;
        if let Some(s) = self.small_mut() {
            if s.view.showing_card() {
                s.view.return_to_chat();
                if let Some(id) = active {
                    self.forward_path.push(compact::Destination::Card(id));
                }
                return true;
            }
            if s.view.surface_mut().dismiss_popovers() {
                return true;
            }
        }
        if self.in_queue {
            return self.inbox_back();
        }
        if self.return_to_inbox() {
            return true;
        }
        if !self.on_list() {
            return self.back_to_list();
        }
        let changed = self.roster.lane_expanded() && self.roster.key(roster::Press::Escape);
        if changed {
            if let Some(bot) = self.lane.as_ref().and_then(|l| l.bot()) {
                self.forward_path.push(compact::Destination::Threads(bot));
            }
            self.layout();
        }
        changed
    }
    fn mouse_down(&mut self, ws: &mut WorkspaceDoc, x: f32, y: f32, ctrl: bool) -> bool {
        self.panel_entered = None;
        self.header_press = None;
        self.list_tip.clear();
        self.pointer = (x, y);
        if self.search.is_some() {
            return self.search_press(x, y);
        }
        if let Some(dialog) = self.creation.dialog_mut() {
            let outcome = dialog.mouse_down(x, y);
            self.settle_creation(outcome);
            return true;
        }
        if let Some(form) = self.roster.room_form_mut() {
            return form.press(&mut self.engine, x, y);
        }
        if let Some(dialog) = self.voice.consent.as_mut() {
            let answer = dialog.mouse_down(&mut self.engine, self.viewport, x, y);
            return self.consent(answer);
        }
        if let Some(menu) = self.menu.as_ref() {
            if let Some((i, 0)) = menu.popup.pressable_control_at(self.viewport, x, y) {
                return self.choose_routine_pencil(i);
            }
            let i = menu.popup.item_at(self.viewport, x, y);
            if i.is_none()
                && menu
                    .parent
                    .as_ref()
                    .is_some_and(|p| p.item_at(self.viewport, x, y).is_some())
            {
                return true;
            }
            return self.choose(i);
        }
        if self.context_at(x, y) {
            return self.toggle_details();
        }
        if let Some(side) = self.divider_at(x, y) {
            let width = match side {
                Side::List => self.list.w,
                Side::Details => self.panel.area.w,
            };
            self.columns.drag = Some(Resize {
                side,
                start_x: x,
                width,
                prior_rail: self.columns.rail,
            });
            return true;
        }
        if self.compact {
            self.compact_focus = None;
            if let Some(b) = self
                .buttons()
                .iter()
                .copied()
                .find(|&b| self.button_bounds(b).is_some_and(|r| r.contains(x, y)))
            {
                return self.compact_action(b);
            }
            let list_drag = self.split_chat()
                && !self.panel.floating
                && self.list.contains(x, y)
                && self.list_header_drag_at(x, y);
            if list_drag || (self.active.is_none() && self.header().contains(x, y)) {
                self.outgoing = Some(WindowRequest::Drag);
                return true;
            }
            // The name also opens the thread picker. Commit its click only
            // on release so a drag can start anywhere between the buttons.
            if !self.panel.floating
                && self
                    .small()
                    .is_some_and(|s| s.view.draggable_header(x - self.body.x, y - self.body.y))
            {
                self.header_press = Some((x, y));
                return true;
            }
        }
        if self.room_button().is_some_and(|r| r.contains(x, y)) {
            self.focus_chip();
            return self.current_menu((x, y));
        }
        if self.caption_at(x, y) {
            return self.caption_press(x, y);
        }
        let zone = self.region(x, y);
        if self.panel.floating && zone != Focus::Pane && (self.compact || zone != Focus::List) {
            return self.pane_action(library::Action::Escape);
        }
        self.capture = Some(zone);
        self.focus_on(zone);
        let body = self.body;
        let handled = match zone {
            Focus::List => self
                .roster
                .mouse_down_with(self.list, self.list.y, x, y, ctrl),
            Focus::Chat => self
                .body_view_mut()
                .is_some_and(|v| v.mouse_down(ws, x - body.x, y - body.y, ctrl)),
            Focus::Pane => {
                if !self.panel.press_scrollbar(x, y) {
                    self.panel.pressed = self.panel.hit(x, y);
                    self.panel.focus = self.panel.pressed;
                    self.panel.search_click(x, y);
                }
                true
            }
        };
        handled
    }
    fn mouse_move(&mut self, x: f32, y: f32) -> bool {
        if let Some(search) = &mut self.search {
            self.pointer = (x, y);
            return search.hover(&mut self.engine, x, y);
        }
        let old_divider = self.divider_at(self.pointer.0, self.pointer.1);
        self.pointer = (x, y);
        if let Some(dialog) = self.creation.dialog_mut() {
            return dialog.mouse_move(x, y);
        }
        if let Some((a, b)) = self.header_press {
            if (a - x).hypot(b - y) > 4. {
                self.header_press = None;
                self.outgoing = Some(WindowRequest::Drag);
            }
            return true;
        }
        if let Some(form) = self.roster.room_form_mut() {
            return form.hover(&mut self.engine, x, y);
        }
        if let Some(dialog) = self.voice.consent.as_mut() {
            return dialog.mouse_move(&mut self.engine, self.viewport, x, y);
        }
        if let Some(menu) = self.menu.as_mut() {
            menu.popup.hover = menu.popup.item_at(self.viewport, x, y);
            if menu.popup.hover == Some(0) && menu.parent.is_none() {
                self.open_filter_choices();
            }
            return true;
        }
        if let Some(drag) = self.columns.drag {
            return self.resize_column(drag, x);
        }
        if self.panel.drag.is_some() {
            return self.panel.drag_to(y);
        }
        if self.divider_at(x, y).is_some() {
            self.list_tip.clear();
            self.roster.clear_hover();
            self.panel.hot = None;
            return old_divider.is_none();
        }
        let zone = self.capture.unwrap_or_else(|| self.region(x, y));
        let old = self.panel.hot;
        self.panel.hot = self.panel.hit(x, y);
        let body = self.body;
        let mut changed = old_divider.is_some() || old != self.panel.hot;
        if zone == Focus::List {
            changed |= self.roster.mouse_move(self.list, self.list.y, x, y);
        } else {
            changed |= self.roster.clear_hover();
        }
        if zone == Focus::Chat
            && let Some(v) = self.body_view_mut()
        {
            changed |= v.mouse_move(x - body.x, y - body.y);
        }
        let tip = if self.capture.is_some() {
            None
        } else if let Some(rect) = self.context_button().filter(|r| r.contains(x, y)) {
            Some(
                koru_ui::TooltipContent::new(
                    1u64 << 61,
                    rect,
                    MenuAction::ThreadDetails.label().into_owned(),
                )
                .with_optional_shortcut(koru_keys::show_hint(
                    koru_keys::ShortcutId::ToggleContext,
                    koru_keys::Section::Tooltip,
                )),
            )
        } else if let Some(tip) = self.compact_tooltip(x, y) {
            Some(tip)
        } else if zone == Focus::List {
            self.roster
                .rail_tooltip(self.list, self.list.y, x, y)
                .map(|(id, r, label)| koru_ui::TooltipContent::new(id, r, label).wrapped())
        } else {
            None
        };
        changed |= self.list_tip.set_hover(tip, Instant::now());
        changed || self.header().contains(x, y)
    }
    fn mouse_up(&mut self, ws: &mut WorkspaceDoc) -> bool {
        if let Some(search) = &mut self.search {
            search.release();
            return true;
        }
        if let Some(dialog) = self.creation.dialog_mut() {
            return dialog.mouse_up();
        }
        if let Some((x, y)) = self.header_press.take() {
            let body = self.body;
            if let Some(s) = self.small_mut() {
                s.view.click_header(x - body.x, y - body.y);
            }
            self.requests();
            return true;
        }
        if self.columns.drag.take().is_some() {
            if self.rail_hidden() {
                self.roster.clear_hover();
                self.roster.clear_focus();
                self.list_tip.clear();
                if self.focus == Focus::List {
                    self.focus_on(Focus::Chat);
                }
            }
            return true;
        }
        if let Some(form) = self.roster.room_form_mut() {
            self.capture = None;
            return form.release();
        }
        if self.voice.consent.is_some() {
            return true;
        }
        let handled = match self.capture.take() {
            Some(Focus::List) => {
                self.roster.drop_outside(self.pointer, self.viewport) || self.roster.mouse_up()
            }
            Some(Focus::Chat) => self.body_view_mut().is_some_and(|v| v.mouse_up(ws)),
            Some(Focus::Pane) => {
                self.panel.drag = None;
                let (x, y) = self.pointer;
                self.panel
                    .pressed
                    .take()
                    .filter(|k| self.panel.hit(x, y) == Some(*k))
                    .and_then(|k| self.panel.action(k))
                    .is_some_and(|a| self.pane_action(a))
            }
            None => false,
        };
        self.requests() || handled
    }
    fn mouse_double_click(&mut self, ws: &WorkspaceDoc, x: f32, y: f32) -> bool {
        if self.search.is_some() {
            return true;
        }
        if self.voice.consent.is_some()
            || self.creation.visible()
            || self.roster.room_form().is_some()
        {
            return true;
        }
        if let Some(side) = self.divider_at(x, y) {
            self.columns.drag = None;
            match side {
                Side::List => {
                    self.columns.rail = if self.columns.rail == FloatingRail::Compact {
                        FloatingRail::Expanded(None)
                    } else {
                        FloatingRail::Compact
                    };
                }
                Side::Details => self.columns.details = None,
            }
            self.layout();
            return true;
        }
        if self.context_at(x, y) {
            return true;
        }
        if self.menu.is_none() && !self.panel.floating && self.list.contains(x, y) {
            return self.roster.double_click_bot(self.list, self.list.y, x, y);
        }
        if self.caption_at(x, y) && caption::direct_hit(self.header(), x, y).is_none() {
            self.outgoing = Some(WindowRequest::ToggleMaximise);
            return true;
        }
        let r = self.body;
        self.menu.is_none()
            && !self.panel.floating
            && r.contains(x, y)
            && self
                .body_view_mut()
                .is_some_and(|v| v.mouse_double_click(ws, x - r.x, y - r.y))
    }
    fn context_menu(&mut self, ws: &mut WorkspaceDoc, x: f32, y: f32) -> bool {
        if self.search.is_some() {
            return true;
        }
        if self.voice.consent.is_some()
            || self.creation.visible()
            || self.roster.room_form().is_some()
        {
            return true;
        }
        self.menu = None;
        if self.panel.floating {
            return true;
        }
        if self.room_button().is_some_and(|r| r.contains(x, y)) {
            return self.current_menu((x, y));
        }
        if self.list.contains(x, y) {
            self.focus_on(Focus::List);
            let handled = self.roster.context_menu(self.list, self.list.y, x, y);
            return self.menu_requests() || handled;
        }
        let r = self.body;
        if !r.contains(x, y) {
            return false;
        }
        self.focus_on(Focus::Chat);
        self.body_view_mut()
            .is_some_and(|v| v.context_menu(ws, x - r.x, y - r.y))
            || self.current_menu((x, y))
    }
    fn scroll_by(&mut self, d: MouseScrollDelta) {
        if self.voice.consent.is_some() {
            return;
        }
        if self.menu.is_some() {
            return;
        }
        let dy = match d {
            MouseScrollDelta::LineDelta(_, y) => y * theme::role::ui().metrics.line_height * 3.,
            MouseScrollDelta::PixelDelta(p) => p.y as f32,
        };
        if let Some(search) = &mut self.search {
            search.scroll(dy);
            return;
        }
        if let Some(dialog) = self.creation.dialog_mut() {
            dialog.scroll_by(dy);
            return;
        }
        if let Some(form) = self.roster.room_form_mut() {
            form.scroll(dy);
            return;
        }
        let (x, y) = self.pointer;
        if self.panel.floating {
            self.panel.scroll_by(dy);
            return;
        }
        match self.region(x, y) {
            Focus::List => self.roster.scroll_by(dy),
            Focus::Pane => self.panel.scroll_by(dy),
            Focus::Chat => {
                if let Some(body) = self.body_view_mut() {
                    body.scroll_by(d);
                }
            }
        }
    }
    fn cursor_icon(&self) -> CursorIcon {
        if let Some(search) = &self.search {
            return search.cursor(self.pointer);
        }
        if let Some(dialog) = self.creation.dialog() {
            return dialog.cursor(self.pointer.0, self.pointer.1);
        }
        if let Some(form) = self.roster.room_form() {
            return form.cursor(self.pointer.0, self.pointer.1);
        }
        if let Some(dialog) = self.voice.consent.as_ref() {
            return dialog.cursor();
        }
        let (x, y) = self.pointer;
        if self.columns.drag.is_some() || self.divider_at(x, y).is_some() {
            return CursorIcon::ColResize;
        }
        if self.context_at(x, y) {
            return CursorIcon::Pointer;
        }
        if self.region(x, y) == Focus::Chat
            && self.menu.is_none()
            && let Some(body) = self.body_view()
        {
            body.cursor_icon()
        } else {
            CursorIcon::Default
        }
    }

    fn draw(
        &mut self,
        scene: &mut Scene,
        workspace: &Workspace,
        images: &ImageCache,
        root: Affine,
        caret: bool,
        pointer: (f32, f32),
    ) {
        let bounds = scene::rect(0., 0., self.viewport.0, self.viewport.1);
        #[cfg(windows)]
        if let Some(taskbar) = &mut self.taskbar {
            taskbar.sync(self.roster.icon_snapshot(), &mut self.engine);
        }
        let _scope = koru_draw::inspect::scope("Chats window", "container", root, bounds, |_| {});
        if self.compact {
            scene::floating_panel(
                scene,
                root,
                0.,
                0.,
                self.viewport.0,
                self.viewport.1,
                &scene::Panel::popover(theme::NAV_PAD),
            );
        } else {
            scene::fill(scene, root, theme::p().pane_bg, &bounds);
        }
        // Moving into or out of an Inbox detail swaps the static tray and
        // the Back button, even when the queue changed asynchronously.
        if self.split_chat()
            && self.in_queue
            && self.buttons().contains(&compact::Button::Back)
                != self.button_bounds(compact::Button::Back).is_some()
        {
            if self.compact_focus == Some(compact::Button::Back) {
                self.compact_focus = None;
            }
            self.layout();
        }
        let header = self.header();
        // The filter can also be cleared from the list's Show all action.
        // Refresh its cached plate only when the interaction state changes.
        let filter = compact::Button::Unread;
        if self.compact
            && let Some((_, frame)) = &self.chrome
            && let Some(n) = frame.node(filter.key())
            && (n.state.selected != self.roster.only_unread()
                || n.state.focused != (self.compact_focus == Some(filter))
                || n.state.hovered != n.rect.contains(self.pointer.0, self.pointer.1))
        {
            self.layout();
        }
        if let Some((tree, frame)) = &self.chrome {
            frame.paint(tree, scene, root, &mut self.engine);
        }
        if self.compact {
            self.draw_buttons(scene, root);
        }
        let list = self.list;
        if list.w > 0. {
            let bounds = scene::rect(list.x, list.y, list.w, list.h);
            let _list =
                koru_draw::inspect::scope("Chats sidebar", "navigation", root, bounds, |_| {});
            scene::fill(scene, root, theme::p().pane_bg, &bounds);
            self.roster
                .draw(scene, root, &mut self.engine, list, list.y);
        }
        let r = self.body;
        let caret = caret
            && self.focus == Focus::Chat
            && self.menu.is_none()
            && self.compact_focus.is_none();
        if let Some(body) = self.body_view_mut() {
            let bounds = scene::rect(r.x, r.y, r.w, r.h);
            let _body =
                koru_draw::inspect::scope("Selected chat", "container", root, bounds, |_| {});
            scene.push_clip_layer(vello::peniko::Fill::NonZero, root, &bounds);
            body.draw(
                scene,
                workspace,
                images,
                root * Affine::translate((r.x as f64, r.y as f64)),
                caret,
                (pointer.0 - r.x, pointer.1 - r.y),
            );
            scene.pop_layer();
        }
        if !self.compact {
            if let Some(rect) = self.context_button() {
                use koru_ui::icon_button;
                icon_button::draw_toned(
                    scene,
                    root,
                    &mut self.engine,
                    rect,
                    koru_draw::icons::PANEL_RIGHT,
                    icon_button::State {
                        hovered: rect.contains(pointer.0, pointer.1),
                        active: self.section.is_some(),
                        disabled: false,
                    },
                    icon_button::Tone::Quiet,
                );
            }
            caption::draw_direct_controls(
                scene,
                root,
                &mut self.engine,
                header,
                caption::State {
                    hovered: caption::direct_hit(header, pointer.0, pointer.1),
                    maximized: self.maximized,
                    menu: caption::MenuVisual::Static,
                },
            );
        }
        if self.panel.data.is_some() || (self.compact && self.section.is_some()) {
            let a = self.panel.area;
            // Reveal from the trailing edge without reflowing the conversation
            // or the pane. Its hit targets stay in their final positions.
            if let Some(start) = self.panel_entered {
                let t = start.elapsed().as_secs_f32() * 1000. / theme::PANEL_SLIDE_MS;
                if t >= 1. {
                    self.panel_entered = None;
                } else {
                    let width = (a.w + 2. * theme::NAV_PAD) * koru_draw::anim::ease_out_cubic(t);
                    let x = if crate::format::lang().is_rtl() {
                        0.
                    } else {
                        self.viewport.0 - width
                    };
                    scene.push_clip_layer(
                        vello::peniko::Fill::NonZero,
                        root,
                        &scene::rect(x, 0., width, self.viewport.1),
                    );
                }
            }
            let bounds = scene::rect(a.x, a.y, a.w, a.h);
            let _pane =
                koru_draw::inspect::scope("Chat details", "container", root, bounds, |_| {});
            if self.panel.floating {
                scene::floating_panel(
                    scene,
                    root,
                    a.x,
                    a.y,
                    a.w,
                    a.h,
                    &scene::Panel::popover(theme::NAV_PAD),
                );
            } else {
                scene::fill(scene, root, theme::p().pane_bg, &bounds);
            }
            if self.panel.data.is_some() {
                self.panel.paint(&mut self.engine, scene, root);
            } else {
                let loading = el::col("Loading chat details")
                    .pad(Space::S4)
                    .child(el::text(t(crate::format::lang(), Words::BotsLoading)).role(roles::ROW));
                let frame =
                    loading.layout(&mut self.engine, &mut self.cache, a, el::FrameCx::root());
                frame.paint(&loading, scene, root, &mut self.engine);
            }
            if self.panel_entered.is_some() {
                scene.pop_layer();
            }
        }
        self.draw_dividers(scene, root);
        if let Some(search) = &mut self.search {
            search.draw(&self.roster, &mut self.engine, scene, root, self.viewport);
        } else if let Some(dialog) = self.creation.dialog() {
            dialog.draw(scene, root, &mut self.engine);
        } else if let Some(form) = self.roster.room_form_mut() {
            form.draw(scene, root, &mut self.engine, self.viewport);
        } else if let Some(dialog) = self.voice.consent.as_ref() {
            dialog.draw(scene, root, &mut self.engine, self.viewport);
        } else if let Some(menu) = &self.menu {
            if let Some(parent) = &menu.parent {
                parent.draw_inspected(scene, root, &mut self.engine, self.viewport, &[true], None);
            }
            menu.popup.draw_inspected(
                scene,
                root,
                &mut self.engine,
                self.viewport,
                &vec![true; menu.popup.items().len()],
                menu.parent.as_ref().map(|p| p.row_instance(0)),
            );
        } else if self.roster.room_form().is_none() {
            self.list_tip.draw(
                scene,
                root,
                &mut self.engine,
                Rect::new(0., 0., self.viewport.0, self.viewport.1),
                Instant::now(),
            );
        }
    }

    fn take_pane_request(&mut self) -> Option<koru_workspace_host::PaneRequest> {
        use koru_workspace_host::PaneRequest;
        if self.creation.visible() {
            return self.creation.folder_request();
        }
        if let Some(request) = self.voice.pending.pop_front() {
            return Some(request);
        }
        if self.in_queue
            && let Some(kind) = self.queue.as_mut().and_then(|q| q.take_reply_picker())
        {
            self.picker = None;
            return Some(crate::mainview::chat_requests::computer_picker(kind));
        }
        let id = self.active?;
        let scope = self.scope?;
        let surface = self.active_chat()?;
        if let Some(path) = surface.take_reveal_path_request() {
            return Some(PaneRequest::RevealPath(path));
        }
        if let Some((name, bytes)) = surface.take_picture_save() {
            return Some(PaneRequest::SavePicture {
                name,
                bytes: std::sync::Arc::from(&bytes[..]),
            });
        }
        if let Some(kind) = surface.take_computer_picker_request() {
            self.picker = Some((id, kind));
            return Some(crate::mainview::chat_requests::computer_picker(kind));
        }
        let import = surface.take_workspace_import_request()?;
        if import.chat != id || import.workspace != scope.workspace {
            surface.workspace_file_imported(import.op, Err("workspace_changed".into()));
            return None;
        }
        self.imports.insert(import.op, id);
        Some(PaneRequest::ImportAiWorkspaceFile {
            op: import.op,
            workspace: koru_core::WorkspaceId::from_uuid(import.workspace.as_uuid()),
            path: import.path,
        })
    }
    fn ai_chat_folder_chosen(&mut self, chosen: std::path::PathBuf) -> bool {
        self.creation.folder_chosen(&chosen)
    }
    fn ai_computer_path_chosen(&mut self, chosen: std::path::PathBuf) -> bool {
        let Some((id, kind)) = self.picker.take() else {
            return self.in_queue
                && self
                    .queue
                    .as_mut()
                    .is_some_and(|q| q.insert_reply_path(&chosen));
        };
        self.visits
            .get_mut(&id)
            .and_then(Visit::conversation_mut)
            .is_some_and(|view| view.computer_path_chosen(kind, chosen))
    }
    fn ai_workspace_file_imported(
        &mut self,
        op: uuid::Uuid,
        result: Result<koru_core::DocumentId, String>,
    ) -> bool {
        let Some(id) = self.imports.remove(&op) else {
            return false;
        };
        let result = result.map(|d| koru_ai_ui::DocumentId::from_uuid(d.as_uuid()));
        self.visits
            .get_mut(&id)
            .and_then(Visit::conversation_mut)
            .is_some_and(|view| view.workspace_file_imported(op, result))
    }
    fn voice_models_changed(&mut self) -> bool {
        self.active_chat()
            .is_some_and(|s| s.set_microphones(super::super::dictation::chat::microphones()))
    }
    fn voice_meter_wanted(&self) -> bool {
        self.active
            .and_then(|id| self.visits.get(&id))
            .and_then(Visit::conversation)
            .is_some_and(|v| v.microphone_meter_wanted())
    }
    fn voice_meter_level(&mut self, level: u8) -> bool {
        self.active_chat()
            .is_some_and(|s| s.set_microphone_level(level))
    }
    fn arm_chat_voice_download(&mut self) {
        self.voice.download = self.active;
    }
    fn show_voice_consent(
        &mut self,
        offer: koru_workspace_host::voice_install::VoiceOffer,
    ) -> bool {
        if self.voice.consent.is_some()
            || self.creation.visible()
            || (self.active.is_none()
                && !(self.in_queue && self.queue.as_ref().is_some_and(|q| q.can_compose_reply())))
            || self.roster.room_form().is_some()
        {
            return false;
        }
        let lang = crate::format::lang();
        self.capture = None;
        self.menu = None;
        // Each dialog retires the previous offer, even in the same chat.
        self.visit = self.visit.wrapping_add(1);
        self.voice.download = self.active;
        self.voice.consent = Some(koru_ui::Confirm::asking(
            t(lang, Words::VoiceConsentTitle),
            offer.consent_body(lang),
            t(lang, Words::VoiceConsentAccept),
            t(lang, Words::VoiceConsentCancel),
        ));
        true
    }
    fn show_voice_download(&mut self, _: String, fraction: Option<f32>) -> bool {
        self.transfer(Some(koru_ai_ui::DictationDownload { fraction }))
    }
    fn update_voice_download(&mut self, message: String, fraction: Option<f32>) -> bool {
        self.show_voice_download(message, fraction)
    }
    fn cancel_voice_download(&mut self, _: String) -> bool {
        self.transfer(None)
    }
    fn clear_voice_download(&mut self) -> bool {
        self.transfer(None)
    }
    fn take_wants_dictation(&mut self) -> bool {
        if self.in_queue {
            return self.queue.as_mut().is_some_and(|q| q.take_reply_voice());
        }
        self.can_speak() && self.active_chat().is_some_and(|s| s.take_wants_dictation())
    }
    fn dictate(&mut self, _: &mut WorkspaceDoc, action: &koru_dictation::DictationAction) -> bool {
        self.speech(action)
    }
    fn dictation_status(&mut self, status: Option<koru_dictation::Status>) -> bool {
        self.status(status)
    }
    fn dictation_records(&self) -> bool {
        self.recording()
    }
    fn dictation_refused(&mut self, refusal: koru_dictation::Refusal) -> bool {
        self.voice.notice = Some((
            super::super::dictation::refusal_key(refusal),
            Instant::now() + Duration::from_secs(5),
        ));
        self.layout();
        true
    }
    fn dictation_hit(&self, x: f32, y: f32) -> bool {
        self.voice_press(x, y).is_some()
    }
    fn dictation_cancel_hit(&self, x: f32, y: f32) -> bool {
        self.voice_press(x, y) == Some(DictationPress::Cancel)
    }
    fn dictation_send_hit(&self, x: f32, y: f32) -> bool {
        self.voice_press(x, y) == Some(DictationPress::StopAndSend)
    }
    fn arm_dictation_send(&mut self) {
        self.arm_send()
    }
    fn dictation_switch_high_accuracy_hit(&self, x: f32, y: f32) -> bool {
        self.voice_press(x, y) == Some(DictationPress::SwitchToHighAccuracy)
    }

    fn window_command_bounds(&self) -> CaptionGeometry {
        if self.compact {
            return Default::default();
        }
        let [minimize, maximize, close] = caption::direct_controls(self.header()).map(|c| c.rect);
        CaptionGeometry {
            minimize: Some(minimize),
            maximize: Some(maximize),
            close: Some(close),
        }
    }
    fn seat_accessibility(&mut self, window: WindowSlot, view: ViewSlot) {
        self.window = window;
        self.slot = view;
    }
    fn semantics_revision(&self) -> u64 {
        self.revision()
    }
    fn semantics(
        &self,
        view: ViewSlot,
        scope: koru_workspace_host::accessibility::Scope,
    ) -> Vec<SemanticNode> {
        let children = self.nodes(view);
        self.surfaces.borrow_mut().publish_root(
            Occurrence::surface(self.window, view, "chats-window", ControlPart::ROOT),
            self.viewport,
            children,
            scope,
        )
    }
    fn accessibility_retired(&self) -> Vec<Occurrence> {
        self.surfaces.borrow_mut().take_retired()
    }
    fn accessibility_focus(&self, view: ViewSlot) -> Option<Occurrence> {
        self.focused_control(view)
    }
    fn accessibility_action(
        &mut self,
        _: &mut WorkspaceDoc,
        target: Occurrence,
        action: accesskit::Action,
        data: Option<&accesskit::ActionData>,
    ) -> bool {
        let handled = self.perform(target, action, data);
        handled && (self.requests() || handled)
    }
}
