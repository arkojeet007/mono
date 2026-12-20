// SPDX-License-Identifier: MPL-2.0
use super::*;
use koru_ai_core::bots::*;

fn new_chat(f: &Fixture, bot_id: BotId) -> koru_ai_core::ChatId {
    let BotResponse::Chat { reference } = f
        .gateway
        .window_command(BotCommand::CreateChat {
            bot_id,
            request_id: BotRequestId::from_uuid(Uuid::new_v4()),
        })
        .unwrap()
    else {
        panic!()
    };
    reference.chat_id
}

#[test]
fn conversation_list_preserves_main_and_byte_limited_cursor_without_losing_rows() {
    let f = Fixture::new();
    let path = if cfg!(windows) {
        format!(r"C:\projects\{}", "x/".repeat(12000))
    } else {
        format!("/projects/{}", "x/".repeat(12000))
    };
    f.fs.entries
        .lock()
        .unwrap()
        .insert(PathBuf::from(&path), true);
    let mut create = form(&f);
    if let BotCommand::CreateBotWithRole { folder, .. } = &mut create {
        *folder = BotFolderChoice::Selected { path };
    }
    let bot = creation(f.gateway.window_command(create).unwrap())
        .bot
        .unwrap();
    let mut expected = std::collections::BTreeSet::from([bot.main_chat]);
    for _ in 0..32 {
        expected.insert(new_chat(&f, bot.id));
    }
    let mut cursor = None;
    let mut actual = vec![];
    let mut pages = 0;
    loop {
        let BotResponse::Chats { page } = f
            .gateway
            .window_command(BotCommand::ListBotChats {
                view: None,
                bot_id: bot.id,
                cursor,
                limit: 100,
            })
            .unwrap()
        else {
            panic!()
        };
        assert!(!page.chats.is_empty());
        assert!(page.view.is_none() && page.chats.iter().all(|c| c.activity.is_none()));
        for conversation in &page.chats {
            assert_eq!(conversation.chat.profile_id, Some(f.store.profile));
            assert_eq!(conversation.chat.bot.as_ref(), Some(&conversation.label));
            assert_eq!(conversation.chat.current_model, bot.config.model);
        }
        actual.extend(page.chats.into_iter().map(|c| c.chat.id));
        pages += 1;
        cursor = page.next_cursor;
        if cursor.is_none() {
            break;
        }
        assert!(pages < 4);
    }
    assert!(pages > 1);
    assert_eq!(actual[0], bot.main_chat);
    assert_eq!(actual.len(), expected.len());
    use koru_ai_core::bots::threads::{Filter, View};
    for filter in [Filter::All, Filter::Assigned, Filter::Routines] {
        let total = if filter == Filter::All { 33 } else { 0 };
        let mut cursor = None;
        let mut found = vec![];
        let mut pages = 0;
        loop {
            let request = BotCommand::ListBotChats {
                bot_id: bot.id,
                limit: 100,
                cursor: None,
                view: Some(View {
                    include_global: false,
                    workspace: f.store.home,
                    filter,
                    search: String::new(),
                    cursor,
                }),
            };
            let reply = f
                .gateway
                .window_command(
                    serde_json::from_value(serde_json::to_value(request).unwrap()).unwrap(),
                )
                .unwrap();
            let encoded = serde_json::to_vec(&reply).unwrap();
            assert!(encoded.len() <= person::MAX_COMMAND_BYTES);
            let BotResponse::Chats { page } =
                serde_json::from_slice::<BotResponse>(&encoded).unwrap()
            else {
                panic!()
            };
            assert!(page.next_cursor.is_none());
            let view = page.view.unwrap();
            assert_eq!(view.total, total);
            for chat in &page.chats {
                let details = chat.activity.as_ref().unwrap();
                assert_eq!(details.thread, chat.chat.id.as_uuid());
                found.push(chat.chat.id);
            }
            pages += 1;
            cursor = view.next;
            let Some(next) = cursor else { break };
            assert_eq!(next.stamp, view.stamp);
            assert_eq!(
                next.after,
                page.chats.last().unwrap().activity.as_ref().unwrap().rank()
            );
            assert!(pages < 5);
        }
        assert_eq!(found.len() as u64, total);
        if filter == Filter::All {
            assert!(pages > 1);
            assert_eq!(found[0], bot.main_chat);
            assert_eq!(
                found.into_iter().collect::<std::collections::BTreeSet<_>>(),
                expected
            );
        }
    }
    assert_eq!(
        actual
            .into_iter()
            .collect::<std::collections::BTreeSet<_>>(),
        expected
    );
    assert_eq!(
        f.gateway
            .window_command(BotCommand::ListBotChats {
                view: None,
                bot_id: bot.id,
                cursor: None,
                limit: 0
            })
            .err(),
        Some(Error::InvalidRequest)
    );
}

#[test]
fn trash_list_keeps_conversation_and_bot_restore_identities_distinct() {
    let f = Fixture::new();
    let bot = creation(f.gateway.window_command(form(&f)).unwrap())
        .bot
        .unwrap();
    let own = new_chat(&f, bot.id);
    let live = new_chat(&f, bot.id);
    let own_request = BotRequestId::from_uuid(Uuid::new_v4());
    f.gateway
        .window_command(BotCommand::TrashChat {
            request_id: own_request,
            bot_id: bot.id,
            chat_id: own,
            expected_revision: 1,
        })
        .unwrap();
    let request = BotRequestId::from_uuid(Uuid::new_v4());
    f.gateway
        .window_command(BotCommand::Trash {
            request_id: request,
            bot_id: bot.id,
            expected_revision: 1,
        })
        .unwrap();
    // The Trash page's Bot rows: the owner's trashed Bots in the workspace.
    let BotResponse::List { bots } = f
        .gateway
        .window_command(BotCommand::ListLifecycle {
            include_global: false,
            workspace: f.store.home,
            lifecycle: koru_ai_core::bots::BotLifecycle::Trashed,
        })
        .unwrap()
    else {
        panic!("a list")
    };
    assert_eq!(bots.len(), 1, "the trashed Bot is listed");
    assert_eq!(bots[0].id, bot.id);
    assert_eq!(
        bots[0].held_by.as_ref().map(|holder| holder.request_id),
        Some(request),
        "with the Trash that holds it, for its Restore"
    );
    let mut cursor = None;
    let mut seen = std::collections::BTreeSet::new();
    loop {
        let BotResponse::TrashedChats { page } = f
            .gateway
            .window_command(BotCommand::ListTrashedBotChats {
                include_global: false,
                workspace: f.store.home,
                cursor,
                limit: 1,
            })
            .unwrap()
        else {
            panic!()
        };
        for item in page.chats {
            assert_eq!(item.restore, BotChatRestore::Bot);
            assert_eq!(item.bot_held_by.unwrap().request_id, request);
            let (expected, kind) = if item.conversation.chat.id == own {
                (own_request, BotLifecycleKind::TrashChat)
            } else {
                (request, BotLifecycleKind::Trash)
            };
            assert_eq!(item.trashed_by.request_id, expected);
            assert_eq!(item.trashed_by.kind, kind);
            assert!(seen.insert(item.conversation.chat.id));
        }
        cursor = page.next_cursor;
        if cursor.is_none() {
            break;
        }
        assert!(seen.len() < 4);
    }
    assert_eq!(
        seen,
        std::collections::BTreeSet::from([bot.main_chat, own, live])
    );
    f.gateway
        .window_command(BotCommand::Restore {
            request_id: BotRequestId::from_uuid(Uuid::new_v4()),
            bot_id: bot.id,
            expected_revision: 2,
            source_request_id: request,
        })
        .unwrap();
    let BotResponse::TrashedChats { page } = f
        .gateway
        .window_command(BotCommand::ListTrashedBotChats {
            include_global: false,
            workspace: f.store.home,
            cursor: None,
            limit: 100,
        })
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(page.chats.len(), 1);
    assert_eq!(page.chats[0].conversation.chat.id, own);
    assert_eq!(page.chats[0].restore, BotChatRestore::Conversation);
    assert!(page.chats[0].bot_held_by.is_none());
    let BotResponse::Chats { page } = f
        .gateway
        .window_command(BotCommand::ListBotChats {
            view: None,
            bot_id: bot.id,
            cursor: None,
            limit: 100,
        })
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(page.chats.len(), 2);
}
