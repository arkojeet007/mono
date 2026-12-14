// SPDX-License-Identifier: MPL-2.0
use super::*;
use koru_ai_core::bots::{BotCommand, BotRequestId, BotResponse};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum FailurePoint {
    Busy,
    Before,
    After,
}

impl Fixture {
    /// Keep the real person command and receipt readers. Lose exactly the
    /// original command's reply before it can reach the window adapter.
    pub(super) fn lose_purge(&mut self, point: FailurePoint, id: Uuid) -> Arc<AtomicUsize> {
        let original = self.gateway.call.clone();
        let lookups = Arc::new(AtomicUsize::new(0));
        let found = lookups.clone();
        let submitted = AtomicBool::new(false);
        self.gateway.call = Arc::new(move |request| {
            if let Command::Read {
                query: Query::PurgeReceipt { .. },
            } = &request.command
            {
                found.fetch_add(1, Ordering::SeqCst);
            }
            if matches!(&request.command,
                Command::PurgeBot { id: existing, .. } | Command::PurgeThread { id: existing, .. } if *existing == id)
                && !submitted.swap(true, Ordering::SeqCst)
            {
                match point {
                    FailurePoint::Busy => return Err(Error::TurnRunning),
                    FailurePoint::Before => return Err(Error::EngineUnavailable),
                    FailurePoint::After => {
                        original(request)?;
                        return Err(Error::EngineUnavailable);
                    }
                }
            }
            original(request)
        });
        lookups
    }

    pub(super) fn managed_files(&self, bot: Uuid, thread: Uuid) -> (PathBuf, PathBuf, PathBuf) {
        let bots = self.gateway.root.join("bots");
        let attachments = bots.join("attachments");
        let bot_root = bots.join(bot.to_string());
        let conversation = attachments.join(thread.to_string());
        let chosen_folder = self.gateway.root.join("chosen-by-user");
        for folder in [
            &bots,
            &attachments,
            &bot_root,
            &conversation,
            &chosen_folder,
        ] {
            self.gateway.files.directory(folder).unwrap();
        }
        (bot_root, conversation, chosen_folder)
    }
}

#[test]
fn only_a_recovered_commit_can_trash_pages_and_remove_managed_folders() {
    for whole in [true, false] {
        for point in [
            FailurePoint::Busy,
            FailurePoint::Before,
            FailurePoint::After,
        ] {
            let mut f = Fixture::new();
            let bot = creation(f.gateway.window_command(form(&f)).unwrap())
                .bot
                .unwrap();
            let memory = BotPage {
                workspace: f.store.home,
                document: DocumentId::new(),
            };
            let request_id = BotRequestId::mint();
            let bot_id = bot.id;
            let (delete, thread) = if whole {
                f.gateway
                    .window_command(BotCommand::SetMemory {
                        request_id: BotRequestId::mint(),
                        bot_id,
                        expected_revision: bot.revision,
                        memory: Some(memory.clone()),
                    })
                    .unwrap();
                f.gateway
                    .window_command(BotCommand::Trash {
                        request_id: BotRequestId::mint(),
                        bot_id,
                        expected_revision: bot.revision + 1,
                    })
                    .unwrap();
                (
                    BotCommand::DeleteBotForever {
                        request_id,
                        bot_id,
                        deleted_by: None,
                    },
                    bot.main_chat,
                )
            } else {
                let BotResponse::Chat { reference } = f
                    .gateway
                    .window_command(BotCommand::CreateChat {
                        request_id: BotRequestId::mint(),
                        bot_id,
                    })
                    .unwrap()
                else {
                    panic!("chat")
                };
                let chat_id = reference.chat_id;
                f.gateway
                    .window_command(BotCommand::TrashChat {
                        request_id: BotRequestId::mint(),
                        bot_id,
                        expected_revision: bot.revision,
                        chat_id,
                    })
                    .unwrap();
                (
                    BotCommand::DeleteChatForever {
                        request_id,
                        bot_id,
                        chat_id,
                    },
                    chat_id,
                )
            };
            let (root, chat, chosen) = f.managed_files(bot.id.as_uuid(), thread.as_uuid());
            let seen = f.lose_purge(point, request_id.as_uuid());
            let result = f.gateway.window_command(delete);
            match point {
                FailurePoint::Busy => {
                    assert_eq!(result.err(), Some(Error::TurnRunning));
                    assert_eq!(seen.load(Ordering::SeqCst), 0);
                }
                FailurePoint::Before => {
                    assert_eq!(result.err(), Some(Error::EngineUnavailable));
                    assert_eq!(seen.load(Ordering::SeqCst), 1);
                }
                FailurePoint::After => {
                    assert!(matches!(
                        result,
                        Ok(BotResponse::DeletedForever { replayed: true, .. })
                    ));
                    assert_eq!(seen.load(Ordering::SeqCst), 1);
                }
            }
            let committed = point == FailurePoint::After;
            assert_eq!(
                f.gateway.files.canonical(&root).is_err(),
                whole && committed
            );
            assert_eq!(f.gateway.files.canonical(&chat).is_err(), committed);
            assert!(f.gateway.files.canonical(&chosen).is_ok());
            let binned = f.store.binned.lock().unwrap();
            if whole && committed {
                assert_eq!(*binned, vec![(bot.config.role, None), (memory, None)]);
            } else {
                assert!(binned.is_empty());
            }
        }
    }
}
