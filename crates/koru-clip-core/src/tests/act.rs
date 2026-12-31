// SPDX-License-Identifier: MPL-2.0

//! The action column (TECHNICAL §10; D39), row by row, against a stub that
//! counts what it is asked to do.

use std::cell::Cell;
use std::time::Instant;

use koru_core::ids::{DocumentId, WorkspaceId};

use crate::act::{self, Act, Failure};
use crate::contract::{Acted, Cause, Code, ErrorMessage, FromHelper, Purpose};
use crate::lookup::Row;

#[derive(Default)]
struct Stub {
    opens: Cell<usize>,
    trashes: Cell<usize>,
}

impl Act for Stub {
    fn open(&self, _clip: DocumentId, _deadline: Instant) -> Result<(), Failure> {
        self.opens.set(self.opens.get() + 1);
        Ok(())
    }

    fn trash(&self, _: WorkspaceId, _: DocumentId, _: Instant) -> Result<(), Failure> {
        self.trashes.set(self.trashes.get() + 1);
        Ok(())
    }
}

fn error(clip: uuid::Uuid, code: Code, cause: Option<Cause>) -> FromHelper {
    FromHelper::Error(ErrorMessage {
        clip_id: Some(clip),
        code,
        cause,
        front: None,
    })
}

#[test]
fn every_row_for_each_action() {
    let clip = uuid::Uuid::new_v4();
    let held = Row::Held {
        workspace: WorkspaceId::new(),
    };
    let acted = Acted { clip_id: clip };
    let unconfirmed = error(clip, Code::Unconfirmed, None);
    let cases = [
        (
            held,
            Purpose::Open,
            FromHelper::Opened(acted.clone()),
            (1, 0),
        ),
        (
            held,
            Purpose::Undo,
            FromHelper::Undone(acted.clone()),
            (0, 1),
        ),
        (
            Row::InTrash,
            Purpose::Open,
            error(clip, Code::ClipGone, Some(Cause::Trash)),
            (0, 0),
        ),
        (
            Row::InTrash,
            Purpose::Undo,
            FromHelper::Undone(acted),
            (0, 0),
        ),
        (
            Row::RemovedForGood,
            Purpose::Undo,
            error(clip, Code::ClipGone, Some(Cause::Removed)),
            (0, 0),
        ),
        (
            Row::OtherStore,
            Purpose::Open,
            error(clip, Code::OtherStore, None),
            (0, 0),
        ),
        (
            Row::NotAFact,
            Purpose::Undo,
            error(clip, Code::KoruUnavailable, None),
            (0, 0),
        ),
        (
            Row::LocatedNotHeld,
            Purpose::Undo,
            unconfirmed.clone(),
            (0, 0),
        ),
        (Row::OnceHeld, Purpose::Open, unconfirmed.clone(), (0, 0)),
        (
            Row::HistoryUnknown,
            Purpose::Undo,
            unconfirmed.clone(),
            (0, 0),
        ),
        (Row::NotFound, Purpose::Open, unconfirmed, (0, 0)),
        (
            held,
            Purpose::Save,
            error(clip, Code::Protocol, None),
            (0, 0),
        ),
    ];
    for (row, purpose, expected, calls) in cases {
        let stub = Stub::default();
        let answer = act::answer(row, purpose, clip, &stub, Instant::now());
        assert_eq!(answer, expected, "{row:?} {purpose:?}");
        assert_eq!(
            (stub.opens.get(), stub.trashes.get()),
            calls,
            "{row:?} {purpose:?}"
        );
    }
}
