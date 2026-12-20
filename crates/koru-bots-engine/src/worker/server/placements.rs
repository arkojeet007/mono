// SPDX-License-Identifier: MPL-2.0
//! Live membership reads run off the engine actor. The actor authenticates
//! each returned request again against the current worker and reservation.
use crate::{
    Database, Error,
    authority::Secret,
    carrier::{Command, Reply, Request},
    membership::ProfileWorkspaces,
    reach::Bot,
};
use std::sync::mpsc;
use uuid::Uuid;

type Checked = (Request, Result<ProfileWorkspaces, Error>);

pub(super) struct Jobs {
    endpoint: koru_ipc::Endpoint,
    authority: Secret,
    send: mpsc::SyncSender<Checked>,
    receive: mpsc::Receiver<Checked>,
    active: usize,
}
const MAX: usize = 8;
impl Jobs {
    pub(super) fn new(endpoint: koru_ipc::Endpoint, authority: Secret) -> Self {
        let (send, receive) = mpsc::sync_channel(MAX);
        Self {
            endpoint,
            authority,
            send,
            receive,
            active: 0,
        }
    }
    fn target(db: &Database, request: &Request) -> Result<Option<(Uuid, Uuid)>, Error> {
        let peer = match &request.command {
            Command::OwnTool { tool, .. } => matches!(
                tool.as_str(),
                "message_bot" | "handoff_in_room" | "suggest_participant"
            ),
            Command::Context { .. } | Command::Claim { .. } | Command::OfferSteer { .. } => false,
            _ => return Ok(None),
        };
        crate::authority::worker(&db.connection, request.worker)?;
        let bot = Bot::read(&db.connection, request.worker.bot)?;
        if !peer && !bot.global {
            return Ok(None);
        }
        if let Command::OfferSteer {
            reservation, turn, ..
        } = &request.command
            && !db.steer_needs_placement(
                request.worker.bot,
                reservation.key.thread,
                *turn,
                super::now_ms(),
            )?
        {
            return Ok(None);
        }
        let owner = Uuid::parse_str(&bot.owner).map_err(|_| Error::NotAllowed)?;
        Ok(Some((owner, bot.home()?)))
    }
    pub(super) fn ready(
        &mut self,
        db: &Database,
        new: impl Iterator<Item = Request>,
    ) -> Vec<(Request, Option<ProfileWorkspaces>)> {
        let mut ready = Vec::new();
        for (request, result) in self.receive.try_iter() {
            self.active -= 1;
            match result {
                Ok(proof) => ready.push((request, Some(proof))),
                Err(Error::NotAllowed)
                    if matches!(
                        request.command,
                        Command::Context { .. } | Command::Claim { .. }
                    ) =>
                {
                    // A proven loss of authority is different from a failed
                    // lookup. Only the former can settle the head as refused.
                    ready.push((
                        request,
                        Some(ProfileWorkspaces {
                            workspace: Uuid::nil(),
                            profile: Uuid::nil(),
                            homes: vec![],
                        }),
                    ));
                }
                Err(_) if matches!(request.command, Command::OfferSteer { .. }) => {
                    ready.push((request, None))
                }
                Err(e) => {
                    let _ = request.reply.try_send(Reply::Refused(e));
                }
            }
        }
        for request in new {
            let (owner, home) = match Self::target(db, &request) {
                Ok(None) => {
                    ready.push((request, None));
                    continue;
                }
                Ok(Some(pair)) => pair,
                Err(e) => {
                    let _ = request.reply.try_send(Reply::Refused(e));
                    continue;
                }
            };
            if self.active >= MAX && matches!(request.command, Command::OfferSteer { .. }) {
                ready.push((request, None));
                continue;
            }
            let reply = request.reply.clone();
            let send = self.send.clone();
            let endpoint = self.endpoint.clone();
            let authority = self.authority.clone();
            if self.active < MAX
                && std::thread::Builder::new()
                    .name("koru-bot membership".into())
                    .spawn(move || {
                        let result = crate::workspace::placement(&endpoint, authority, owner, home);
                        let _ = send.send((request, result));
                    })
                    .is_ok()
            {
                self.active += 1;
            } else {
                let _ = reply.try_send(Reply::Refused(Error::EngineUnavailable));
            }
        }
        ready
    }
}
