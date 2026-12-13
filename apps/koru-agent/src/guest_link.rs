// SPDX-License-Identifier: MPL-2.0
//! Opt-in, pipe-scoped desktop Agent. No root, replication or disk-backed
//! identities. The trusted operator pins the VM's key through its boot log.
use ed25519_dalek::{Signature, VerifyingKey};
use koru_bots_engine::messages::Envelope;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io::{BufRead, Read, Write},
    time::{Duration, Instant},
};
use uuid::Uuid;

#[cfg(test)]
mod tests;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Registration {
    allocation: Uuid,
    generation: u64,
    bot: Uuid,
    key: [u8; 32],
    signature: Vec<u8>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Published {
    bot: Uuid,
    thread: Uuid,
    request: Uuid,
    sequence: u64,
    answer: String,
}

struct Link {
    bot: Uuid,
    key: VerifyingKey,
    thread: Option<Uuid>,
    last: u64,
    pending: Option<Uuid>,
}

impl Link {
    fn register(challenge: &[u8; 32], r: Registration) -> Result<Self, ()> {
        if r.bot.is_nil() || r.allocation.is_nil() || r.generation != 1 {
            return Err(());
        }
        let key = VerifyingKey::from_bytes(&r.key).map_err(|_| ())?;
        let mut proof = format!("koru-connect-v1/{}/1/{}/", r.allocation, r.bot).into_bytes();
        proof.extend_from_slice(&r.key);
        proof.extend_from_slice(challenge);
        key.verify_strict(
            &proof,
            &Signature::from_slice(&r.signature).map_err(|_| ())?,
        )
        .map_err(|_| ())?;
        Ok(Self {
            bot: r.bot,
            key,
            thread: None,
            last: 0,
            pending: None,
        })
    }

    fn send(&mut self, body: String) -> Result<Envelope, ()> {
        if self.pending.is_some()
            || body.trim().is_empty()
            || body.len() > 8192
            || body.chars().any(char::is_control)
        {
            return Err(());
        }
        let id = Uuid::new_v4();
        self.pending = Some(id);
        Ok(Envelope {
            id,
            to: self.bot,
            thread: self.thread,
            in_reply_to: None,
            body,
            attachments: vec![],
            references: vec![],
            deadline_ms: None,
            reply_to: Default::default(),
        })
    }

    fn published(&mut self, payload: &str, signature: &[u8]) -> Result<String, ()> {
        self.key
            .verify_strict(
                payload.as_bytes(),
                &Signature::from_slice(signature).map_err(|_| ())?,
            )
            .map_err(|_| ())?;
        let p: Published = serde_json::from_str(payload).map_err(|_| ())?;
        if p.bot != self.bot
            || p.thread.is_nil()
            || self.thread.is_some_and(|id| id != p.thread)
            || Some(p.request) != self.pending
            || p.sequence <= self.last
            || p.answer.trim().is_empty()
            || p.answer.len() > 65536
        {
            return Err(());
        }
        self.pending = None;
        self.last = p.sequence;
        self.thread = Some(p.thread);
        Ok(p.answer)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
enum Request {
    Register(Registration),
    Send(String),
    Published { payload: String, signature: Vec<u8> },
}

fn reply(value: Value) -> Result<(), ()> {
    let mut out = std::io::stdout().lock();
    writeln!(out, "{value}")
        .and_then(|_| out.flush())
        .map_err(|_| ())
}

pub fn run() -> Result<(), ()> {
    let mut nonce = [0u8; 32];
    nonce[..16].copy_from_slice(Uuid::new_v4().as_bytes());
    nonce[16..].copy_from_slice(Uuid::new_v4().as_bytes());
    let now = Instant::now();
    reply(json!({"challenge":nonce}))?;
    let mut input = std::io::stdin().lock();
    let mut link: Option<Link> = None;
    loop {
        let mut line = String::new();
        if input
            .by_ref()
            .take(524289)
            .read_line(&mut line)
            .map_err(|_| ())?
            == 0
        {
            return if link.is_some_and(|l| l.pending.is_none()) {
                Ok(())
            } else {
                Err(())
            };
        }
        if !line.ends_with('\n') || line.len() > 524288 || now.elapsed() > Duration::from_secs(125)
        {
            return Err(());
        }
        let request: Request = serde_json::from_str(&line).map_err(|_| ())?;
        match request {
            Request::Register(registration)
                if link.is_none() && now.elapsed() < Duration::from_secs(5) =>
            {
                link = Some(Link::register(&nonce, registration)?);
                reply(json!({"registered":true}))?;
            }
            Request::Send(body) => reply(json!({"envelope":link.as_mut().ok_or(())?.send(body)?}))?,
            Request::Published { payload, signature } => {
                reply(json!({"answer":link.as_mut().ok_or(())?.published(&payload,&signature)?}))?
            }
            _ => return Err(()),
        }
    }
}
