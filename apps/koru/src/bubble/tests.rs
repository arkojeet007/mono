// SPDX-License-Identifier: MPL-2.0
use super::*;
#[test]
fn working_face_stops_when_hidden_idle_or_motion_is_reduced() {
    let mut bubble = Bubble::new(Scope {
        owner: 1,
        profile: uuid::Uuid::new_v4(),
        workspace: koru_store_core::ids::WorkspaceId::new(),
    });
    bubble.faces.set_reduced_motion(false);
    assert!(!bubble.animating());
    bubble.faces.set_working(true, Instant::now());
    assert!(bubble.animating());
    bubble.visibility = Visibility::Hidden;
    assert!(!bubble.animating());
    bubble.visibility = Visibility::Shown;
    bubble.faces.set_reduced_motion(true);
    assert!(!bubble.animating());
    bubble.faces.set_reduced_motion(false);
    bubble.describe();
    assert!(!bubble.animating());
}

#[test]
fn passive_auxiliary_at_every_scale() {
    let mut icon = Bubble::new(Scope {
        owner: 1,
        profile: uuid::Uuid::new_v4(),
        workspace: koru_store_core::ids::WorkspaceId::new(),
    });
    assert!(icon.is_auxiliary() && !icon.is_container());
    for scale in [1., 1.5, 2.] {
        icon.set_viewport(SIZE * scale, SIZE * scale);
        assert_eq!(icon.floating_shape().unwrap().body.w, 48. * scale);
    }
}

impl Bubble {
    pub(crate) fn check_bot_menu_fixture(&mut self, id: uuid::Uuid) {
        self.choices = vec![Choice::Bot(id), Choice::Avatar(id)];
        assert!(self.choose_menu(Some(FIRST_CHOICE)));
        assert_eq!(
            self.take_float_command(),
            Some(FloatCommand::Item {
                workspace: self.local(),
                id,
                action: ItemAction::Pin(None),
            })
        );
        assert!(self.avatar.is_none());
        assert!(self.choose_menu(Some(WORKSPACE)));
        assert!(!self.take_container_request().unwrap().close_on_success);
        assert!(self.take_container_request().is_none());
        self.choices = vec![Choice::Bot(uuid::Uuid::new_v4())];
        assert!(!self.choose_menu(Some(FIRST_CHOICE)));
        assert!(self.take_float_command().is_none());
    }

    pub(crate) fn check_room_menu_fixture(scope: Scope, snapshot: Arc<Snapshot>, id: uuid::Uuid) {
        let mut icon = Bubble::new(scope);
        icon.snapshot = Some(snapshot.clone());
        icon.choices = vec![Choice::Room(id)];
        assert!(icon.choose_menu(Some(FIRST_CHOICE)));
        assert!(!icon.take_container_request().unwrap().close_on_success);
        assert!(icon.take_float_command().is_none());

        let mut pinned = Bubble::new(scope);
        pinned.attach_item(id);
        let chat = koru_ai_core::ChatId::from_uuid(id);
        let other = koru_ai_core::ChatId::new();
        let update = |position, other_position, archived: bool| Update {
            snapshot: Some(Arc::new(Snapshot {
                rooms: if archived {
                    vec![]
                } else {
                    snapshot.rooms.clone()
                },
                archived_rooms: if archived {
                    snapshot.rooms.clone()
                } else {
                    vec![]
                },
                bots: snapshot.bots.clone(),
                room_replies: vec![(chat, position), (other, other_position)],
                progress: None,
                features: snapshot.features,
                creations: snapshot.creations.clone(),
                activity: snapshot.activity.clone(),
                waiting: None,
            })),
            ..Default::default()
        };
        pinned.receive(update(3, 0, false));
        assert!(pinned.visible_after_restore());
        assert_eq!(pinned.floating_item_scope(), Some((pinned.local(), false)));
        assert!(pinned.icon.faces.is_empty());
        assert_eq!(pinned.item_name(), Some("Review"));
        assert!(matches!(pinned.icon.room, Some((Some(_), _))));
        assert!(pinned.toggle());
        assert!(matches!(pinned.take_float_command(),
            Some(FloatCommand::Item { id: target, action: ItemAction::Focus, .. }) if target == id));
        pinned.painted = pinned.snapshot.clone();
        assert!(pinned.hide());
        pinned.receive(update(3, 1, false));
        assert!(!pinned.visible_after_restore() && !pinned.icon.unread);
        pinned.receive(update(4, 1, false));
        assert!(pinned.visible_after_restore() && pinned.icon.unread);
        pinned.receive(update(4, 1, true));
        assert!(!pinned.visible_after_restore());
        assert!(matches!(pinned.take_float_command(),
            Some(FloatCommand::Item { id: target, action: ItemAction::Forget, .. }) if target == id));
    }

    // Inject the fixture's channel only. Production still owns the whole
    // transition from observed rows through the listener to a native intent.
    pub(crate) fn connect_fixture(&mut self, next: Listener) {
        if self.scope != next.scope {
            self.bind(next.scope);
        }
        self.listener = Some(next);
    }
    pub(crate) fn collect_fixture(&mut self, shown: bool, expects_reveal: bool) {
        self.background_maintain(self.due, false);
        assert_eq!(self.visible_after_restore(), shown);
        let intent = self.take_background_intent();
        if expects_reveal {
            assert!(matches!(intent, Some(BackgroundIntent::SetVisible(true))));
        } else {
            assert!(intent.is_none());
        }
        if shown {
            self.painted = self.snapshot.clone();
        }
    }
    pub(crate) fn assert_split(&self, count: u64) {
        let number =
            koru_i18n::time::LocaleFormat::for_system(Some(crate::format::lang().tag()), None)
                .whole_number_input(count as u32);
        assert_eq!(self.icon.count, (count > 0).then_some(number));
        assert!(!self.icon.stale);
        if self.item.is_some() {
            assert_eq!(self.icon.faces.len(), 1);
        }
    }
    pub(crate) fn park_fixture(&mut self, away: bool) {
        assert!(self.switch_item(away));
        assert!(!self.visible_after_restore());
        assert!(self.snapshot.is_none() && self.icon.faces.is_empty() && self.icon.count.is_none());
    }
    pub(crate) fn idle_fixture(&mut self) {
        self.background_maintain(self.due, false);
    }
    pub(crate) fn snapshot_fixture(&self) -> &Arc<Snapshot> {
        self.snapshot.as_ref().unwrap()
    }
    pub(crate) fn retained_bytes(&self) -> usize {
        size_of::<Self>()
            + self.workspace.capacity()
            + self.label.capacity()
            + self.peers.capacity() * size_of::<uuid::Uuid>()
            + std::mem::size_of_val(self.icon.faces.as_ref())
            + self
                .icon
                .faces
                .iter()
                .map(|(_, n)| n.capacity())
                .sum::<usize>()
            + self.icon.count.as_ref().map_or(0, String::capacity)
    }
    pub(crate) fn assert_reply_dot(&self, thread: u128, position: u64) {
        assert_eq!(
            self.reply,
            Some((
                koru_ai_core::ChatId::from_uuid(uuid::Uuid::from_u128(thread)),
                position
            ))
        );
        assert!(self.icon.unread && self.icon.count.is_none());
        assert!(self.floating_shape().unwrap().badge.is_some());
        assert!(
            self.label
                .contains(t(crate::format::lang(), Word::ChatsStatusUnread))
        );
    }
    pub(crate) fn hide_fixture(&mut self, total: u64) {
        let label =
            koru_i18n::time::LocaleFormat::for_system(Some(crate::format::lang().tag()), None)
                .whole_number_input(total as u32);
        assert_eq!(self.icon.count, (total != 0).then_some(label));
        assert!(self.hide());
        assert!(matches!(
            self.take_background_intent(),
            Some(BackgroundIntent::SetVisible(false))
        ));
        assert!(!self.visible_after_restore());
    }
}

#[test]
fn automatic_workspace_icon_keeps_four_recent_active_faces_in_stable_order() {
    use koru_ai_core::bots::{BotId, BotLifecycle, BotSummary};
    let workspace = koru_store_core::ids::WorkspaceId::new();
    let mut bubble = Bubble::new(Scope {
        owner: 1,
        profile: uuid::Uuid::new_v4(),
        workspace,
    });
    let mut bots = ["A", "B", "C", "D", "E", "F", "G"]
        .map(|name| crate::bots::tests::bot(BotId::mint(), workspace, name, false));
    let names = |b: &Bubble, bots: &[koru_ai_core::bots::Bot]| {
        b.icon_faces(bots)
            .iter()
            .map(|(_, name)| name.as_str())
            .collect::<String>()
    };
    assert_eq!(names(&bubble, &[]), "");
    assert_eq!(names(&bubble, &bots[..1]), "A");
    assert_eq!(names(&bubble, &bots[..3]), "ABC");
    assert_eq!(names(&bubble, &bots), "ABCD");
    for (bot, active_at_ms) in bots.iter_mut().zip([1, 3, 2, 3, 8, 7, 10]) {
        bot.summary = Some(BotSummary {
            active_at_ms,
            ..Default::default()
        });
    }
    bots[6].lifecycle = BotLifecycle::Archived;
    assert_eq!(names(&bubble, &bots), "EFBD");
    bubble.avatar = Some(bots[0].id.as_uuid());
    assert_eq!(names(&bubble, &bots), "A");
    bubble.avatar = Some(bots[6].id.as_uuid());
    assert_eq!(names(&bubble, &bots), "EFBD");
    bubble.attach_item(bots[2].id.as_uuid());
    assert_eq!(names(&bubble, &bots), "C");
}

#[test]
fn workspace_face_uses_latest_activity_then_list_order_while_personal_face_stays_fixed() {
    use koru_ai_core::bots::{BotId, BotLifecycle, BotSummary};
    let workspace = koru_store_core::ids::WorkspaceId::new();
    let mut bubble = Bubble::new(Scope {
        owner: 1,
        profile: uuid::Uuid::new_v4(),
        workspace,
    });
    let mut bots = ["First", "Second"]
        .map(|name| crate::bots::tests::bot(BotId::mint(), workspace, name, false));
    assert!(bubble.face_bot(&[]).is_none());
    assert_eq!(bubble.face_bot(&bots).unwrap().id, bots[0].id);
    bots[1].summary = Some(BotSummary {
        active_at_ms: 50,
        ..Default::default()
    });
    assert_eq!(bubble.face_bot(&bots).unwrap().id, bots[1].id);
    let mut settings = koru_workspace_host::Settings::default();
    bubble.avatar = Some(bots[0].id.as_uuid());
    bubble.capture(&mut settings);
    let mut restored = Bubble::new(bubble.scope);
    restored.adopt_preferences(&settings);
    assert_eq!(restored.face_bot(&bots).unwrap().id, bots[0].id);
    assert_eq!(restored.face_bot(&bots[1..]).unwrap().id, bots[1].id);
    restored.bind(Scope {
        workspace: koru_store_core::ids::WorkspaceId::new(),
        ..bubble.scope
    });
    assert!(restored.avatar.is_none());
    restored.bind(bubble.scope);
    restored.capture(&mut settings);
    bubble.adopt_preferences(&settings);
    assert_eq!(bubble.face_bot(&bots).unwrap().id, bots[1].id);
    bots[0].summary = bots[1].summary.clone();
    assert_eq!(bubble.face_bot(&bots).unwrap().id, bots[0].id);
    bots[0].lifecycle = BotLifecycle::Archived;
    assert_eq!(bubble.face_bot(&bots).unwrap().id, bots[1].id);
    bubble.attach_item(bots[1].id.as_uuid());
    bots[0].lifecycle = Default::default();
    assert_eq!(bubble.face_bot(&bots).unwrap().id, bots[1].id);
    assert!(bubble.face_bot(&bots[..1]).is_none());
}

#[test]
fn workspace_switch_replaces_the_published_bubble_button() {
    let bubble = Bubble::new(Scope {
        owner: 1,
        profile: uuid::Uuid::new_v4(),
        workspace: koru_store_core::ids::WorkspaceId::new(),
    });
    let slot = ViewSlot::from_raw(1);
    let mut window =
        crate::mainview::accessibility::TestWindow::attach(bubble, WindowSlot::from_raw(1), slot);
    let old = window.v.target(slot).locator();
    assert!(window.holds(&old));
    window.v.bind(Scope {
        workspace: koru_store_core::ids::WorkspaceId::new(),
        ..window.v.scope
    });
    assert_eq!(
        window.service(),
        Some(koru_workspace_host::accessibility::Scope::Delta)
    );
    assert!(!window.holds(&old));
    assert!(window.holds(&window.v.target(slot).locator()));
    window.assert_current();
}

#[test]
fn clicks_open_a_peer_drags_do_not_and_retired_actions_are_ignored() {
    let mut b = Bubble::new(Scope {
        owner: 1,
        profile: uuid::Uuid::new_v4(),
        workspace: koru_store_core::ids::WorkspaceId::new(),
    });
    let w = &mut WorkspaceDoc::create(koru_core::WorkspaceId::new(), "fixture").unwrap();
    let action = b.target(b.slot);
    assert!(!b.mouse_down(w, 0., 0., false));
    assert!(b.mouse_down(w, 32., 32., false));
    assert!(b.mouse_move(48., 28.));
    assert!(matches!(
        b.take_window_request(),
        Some(koru_window::WindowRequest::Drag)
    ));
    assert!(!b.mouse_up(w));
    assert_eq!(b.take_float_command(), None);
    assert!(b.mouse_down(w, 32., 32., false));
    assert!(b.mouse_up(w));
    assert_eq!(b.take_float_command(), Some(FloatCommand::Focus));
    assert!(b.sync_workspace_float(true, true, false));
    b.set_window_focused(false);
    assert!(b.mouse_down(w, 32., 32., false));
    assert!(b.mouse_up(w));
    assert_eq!(b.take_float_command(), Some(FloatCommand::CloseCompanion));
    assert!(!b.accessibility_action(w, action, accesskit::Action::Click, None));
    assert!(b.accessibility_action(w, b.target(b.slot), accesskit::Action::Click, None));
    assert_eq!(b.take_float_command(), Some(FloatCommand::CloseCompanion));
    let action = b.target(b.slot);
    b.bind(Scope {
        workspace: koru_store_core::ids::WorkspaceId::new(),
        ..b.scope
    });
    assert!(!b.accessibility_action(w, action, accesskit::Action::Click, None));
    assert!(b.snapshot.is_none() && b.painted.is_none() && b.listener.is_none());
    assert!(!b.hide());
}

#[test]
fn hover_scale_animates_smoothly_honors_reduced_motion_and_avoids_edge_flicker() {
    let t0 = Instant::now();
    let mut anim = HoverScale::new(false);
    assert!(!anim.animating(t0));
    assert_eq!(anim.value(t0), 0.);

    anim.set_hovered(true, t0);
    assert!(anim.animating(t0));
    let mid = anim.value(t0 + Duration::from_millis(55));
    assert!(
        mid > 0.5 && mid < 1.,
        "expected ease-out midpoint, got {mid}"
    );
    let settled = t0 + HOVER_SCALE_DURATION;
    assert!(!anim.animating(settled));
    assert_eq!(anim.value(settled), 1.);

    // Reduced motion jumps straight to the target without animating.
    let mut instant = HoverScale::new(true);
    instant.set_hovered(true, t0);
    assert!(!instant.animating(t0));
    assert_eq!(instant.value(t0), 1.);

    // Hysteresis: entering requires the resting 48px body (x=8..56); once
    // hovered, moving onto the expanded 10% rim (x=6.5) stays hovered until
    // leaving the expanded bounds (x=5.0).
    let mut b = Bubble::new(Scope {
        owner: 1,
        profile: uuid::Uuid::new_v4(),
        workspace: koru_store_core::ids::WorkspaceId::new(),
    });
    b.hover_scale = HoverScale::new(true);
    assert!(!b.mouse_move(6.5, 32.));
    assert!(!b.icon.hover);
    assert!(b.mouse_move(32., 32.));
    assert!(b.icon.hover);
    assert!(!b.mouse_move(6.5, 32.));
    assert!(b.icon.hover);
    assert!(b.mouse_move(5.0, 32.));
    assert!(!b.icon.hover);
}
