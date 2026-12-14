// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::routines::Change;

#[test]
fn routine_receipts_and_writes_have_the_same_destination() {
    let bot = Uuid::new_v4();
    let id = Uuid::new_v4();
    let action = Change::Enable {
        bot,
        routine: Uuid::new_v4(),
        revision: 2,
        enabled: true,
    };
    let read = |query| Command::Read { query };
    assert_eq!(routine_bot(&read(Query::Bot { bot })), None);
    assert_eq!(
        routine_bot(&read(Query::RoutineReceipt {
            id,
            action: action.clone()
        })),
        Some(bot)
    );
    assert_eq!(routine_bot(&Command::Routine { id, action }), Some(bot));
    assert_eq!(
        routine_bot(&read(Query::Routines {
            bot,
            after: None,
            limit: 16
        })),
        Some(bot)
    );
    assert_eq!(routine_bot(&Command::PurgeBot { bot, id }), None);
}
