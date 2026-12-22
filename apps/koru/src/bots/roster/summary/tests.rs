// SPDX-License-Identifier: MPL-2.0
use super::*;
use koru_ai_core::bots::{BotMainPreview, BotSummary};

#[test]
fn dot_is_main_unread_or_pending_result_or_open_request_and_request_overrides_preview() {
    let mut bot = RosterBot::from(crate::bots::tests::bot(
        BotId::mint(),
        WorkspaceId::new(),
        "Scout",
        false,
    ));
    for unread in [false, true] {
        for pending in [0, 1] {
            for requests in [0, 1] {
                for failed in [0, 1] {
                    bot.summary = Some(BotSummary {
                        generated_instructions: None,
                        scope: Default::default(),
                        latest: Some(BotMainPreview {
                            message: koru_ai_core::MessageId::new(),
                            at_ms: 1,
                            text: "Latest reply\nsecond line".into(),
                        }),
                        pending_results: pending,
                        open_requests: requests,
                        failed_starts: failed,
                        active_at_ms: 1,
                    });
                    assert_eq!(
                        needs_attention(&bot, unread, None),
                        unread || pending != 0 || requests != 0 || failed != 0
                    );
                    assert_eq!(
                        needs_attention(&bot, unread, Some(false)),
                        unread || requests != 0 || failed != 0
                    );
                    assert!(needs_attention(&bot, unread, Some(true)));
                    assert_eq!(
                        caption(&bot, Lang::En),
                        if requests > 0 {
                            "needs you"
                        } else if failed > 0 {
                            "couldn't start"
                        } else {
                            "Latest reply second line"
                        }
                    );
                }
            }
        }
    }
}

#[test]
fn flat_rows_clip_preview_and_keep_only_bot_and_menu_keyboard_targets() {
    let mut bot = crate::bots::tests::bot(BotId::mint(), WorkspaceId::new(), "Scout", false);
    bot.summary = Some(BotSummary {
        generated_instructions: None,
        scope: Default::default(),
        latest: Some(BotMainPreview {
            message: koru_ai_core::MessageId::new(),
            at_ms: 1,
            text: "A long last reply ".repeat(35),
        }),
        pending_results: 1,
        open_requests: 0,
        failed_starts: 0,
        active_at_ms: 1,
    });
    let mut roster = BotsRoster::default();
    roster.take(Ok(vec![bot.clone()]));
    #[cfg(all(windows, feature = "cloud-bot-preview"))]
    {
        assert!(roster.has_unread(bot.id));
        roster.set_cloud_queues([(bot.id, true)].into());
        assert!(roster.update_cloud_queue(bot.id, false));
        assert!(!roster.has_unread(bot.id));
        roster.set_cloud_queues(Default::default());
        assert!(roster.has_unread(bot.id));
    }
    let mut renamed = bot.clone();
    renamed.config.name = "Scout renamed".into();
    renamed.summary = None;
    assert!(roster.know_bot(RosterBot::from(renamed)));
    assert_eq!(roster.row(bot.id).unwrap().summary, bot.summary);
    assert_eq!(
        roster.keyboard_stops(),
        vec![row_key(bot.id), more_key(bot.id)]
    );
    for (width, selected) in [(220.0, false), (220.0, true), (320.0, true)] {
        roster.set_current_conversation(selected.then_some((bot.id, bot.main_chat)));
        roster.with_input_frame(Rect::new(0.0, 0.0, width, 700.0), 0.0, |_, frame| {
            assert!(!frame.nodes.iter().any(|n| n.name == "Bot activity"));
            let name = frame.nodes.iter().find(|n| n.name == "Bot name").unwrap();
            let preview = frame
                .nodes
                .iter()
                .find(|n| n.name == "Bot last message")
                .unwrap();
            assert!(preview.rect.y >= name.rect.y + name.rect.h);
            assert!(preview.rect.x + preview.rect.w <= width);
            assert!(preview.rect.h < 40.0, "preview remains one clipped line");
        });
    }
    assert!(
        roster
            .accessible_name(roster.row(bot.id).unwrap())
            .contains("A long last reply")
    );
}

/// **The most recently active Bot is listed first** (Steven, 2026-11-25:
/// "Sort bots by latest activity to the top"), whatever order the service
/// listed them in; one with no activity yet goes last.
#[test]
fn the_most_recently_active_bot_is_listed_first() {
    let workspace = WorkspaceId::new();
    let active = |name: &str, at: i64| {
        let mut bot = crate::bots::tests::bot(BotId::mint(), workspace, name, false);
        bot.summary = Some(BotSummary {
            generated_instructions: None,
            scope: Default::default(),
            latest: None,
            pending_results: 0,
            open_requests: 0,
            failed_starts: 0,
            active_at_ms: at,
        });
        RosterBot::from(bot)
    };
    let mut roster = BotsRoster::default();
    roster.listed_for_test(vec![
        active("Scout", 10),
        active("Quiet", 0),
        active("Marketing", 30),
        active("CFO", 20),
    ]);
    roster.apply_order();
    let names: Vec<_> = roster.rows().map(|row| row.name.as_str()).collect();
    assert_eq!(names, ["Marketing", "CFO", "Scout", "Quiet"]);
}
