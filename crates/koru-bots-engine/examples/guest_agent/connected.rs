// SPDX-License-Identifier: MPL-2.0
//! Single-owner qualification transport. The host verifies the public key
//! against the private boot console and the committed allocation before use.
use ed25519_dalek::{Signer, SigningKey};
use koru_bots_engine::{
    messages::{Accepted, Envelope, Message, Receipt},
    person::{self, Query},
    worker::{Bootstrap, Command, Reply},
};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpStream,
    time::{Duration, Instant},
};
use uuid::Uuid;

type Result<T> = std::result::Result<T, &'static str>;

pub(super) struct Link {
    enrollment: fs::File,
    key: SigningKey,
    stream: BufReader<TcpStream>,
    bot: Uuid,
    deadline: Instant,
}

impl Drop for Link {
    fn drop(&mut self) {
        // A concurrently forked child may temporarily hold a duplicate
        // descriptor until exec. Revoke the link before closing our copy.
        let _ = self.enrollment.unlock();
    }
}

impl Link {
    pub fn enroll(bot: Uuid, bootstrap: &mut Bootstrap) -> Result<Self> {
        let allocation: Uuid = fs::read_to_string("/etc/koru-connected")
            .map_err(|_| "allocation")?
            .trim()
            .parse()
            .map_err(|_| "allocation")?;
        if allocation.is_nil() || bot.is_nil() {
            return Err("allocation");
        }
        let mut seed = [0; 32];
        fs::File::open("/dev/urandom")
            .and_then(|mut f| f.read_exact(&mut seed))
            .map_err(|_| "entropy")?;
        let key = SigningKey::from_bytes(&seed);
        seed.fill(0);
        let public = key.verifying_key().to_bytes();
        let mut socket =
            TcpStream::connect_timeout(&"192.0.2.1:9040".parse().unwrap(), Duration::from_secs(3))
                .map_err(|_| "control")?;
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .map_err(|_| "control")?;
        socket
            .set_write_timeout(Some(Duration::from_secs(3)))
            .map_err(|_| "control")?;
        let mut nonce = [0; 32];
        socket.read_exact(&mut nonce).map_err(|_| "challenge")?;
        // Exactly generation one, a fresh disk and a fresh key for this proof.
        let mut proof = format!("koru-connect-v1/{allocation}/1/{bot}/").into_bytes();
        proof.extend_from_slice(&public);
        proof.extend_from_slice(&nonce);
        let digest = Sha256::digest(&proof);
        let tag: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        println!("KORU_BOOT_PROOF {tag}");
        socket
            .write_all(&public)
            .and_then(|_| socket.write_all(&key.sign(&proof).to_bytes()))
            .map_err(|_| "challenge")?;
        let mut ack = [0; 2];
        socket.read_exact(&mut ack).map_err(|_| "denied")?;
        if &ack != b"OK" {
            return Err("denied");
        }
        Ok(Self {
            enrollment: bootstrap
                .bind_qualification(allocation, bot, &digest.into())
                .map_err(|_| "enroll")?,
            key,
            stream: BufReader::new(socket),
            bot,
            deadline: Instant::now() + Duration::from_secs(115),
        })
    }

    fn cancelled(&mut self) -> Result<bool> {
        if self.stream.buffer().is_empty() {
            let socket = self.stream.get_ref();
            socket.set_nonblocking(true).map_err(|_| "control")?;
            let ready = socket.peek(&mut [0]);
            socket.set_nonblocking(false).map_err(|_| "control")?;
            match ready {
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return Ok(false),
                Ok(0) | Err(_) => return Err("disconnected"),
                Ok(_) => {}
            }
        }
        self.stream
            .get_ref()
            .set_read_timeout(Some(Duration::from_secs(1)))
            .map_err(|_| "control")?;
        let mut cancel = [0; 5];
        self.stream
            .read_exact(&mut cancel)
            .map_err(|_| "disconnected")?;
        if &cancel != b"null\n" {
            return Err("unexpected_request");
        }
        Ok(true)
    }

    fn serve(&mut self, call: &impl Fn(Command) -> Reply) -> Result<()> {
        let person = |command| match call(Command::Person(person::Request {
            owner: "fixture".into(),
            sender: "person:fixture".into(),
            command,
        })) {
            Reply::Person(reply) => Ok(reply.0),
            _ => Err("person_refused"),
        };
        let mut thread = None;
        loop {
            let left = self.deadline.saturating_duration_since(Instant::now());
            self.stream
                .get_mut()
                .set_read_timeout(Some(left))
                .map_err(|_| "timeout")?;
            writeln!(self.stream.get_mut(), "{}", json!({"ready":true}))
                .map_err(|_| "closed_pipe")?;
            let mut line = String::new();
            self.stream
                .by_ref()
                .take(49153)
                .read_line(&mut line)
                .map_err(|_| "timeout")?;
            if !line.ends_with('\n') || line.len() > 49152 {
                return Err("message_limit");
            }
            let Some(envelope) =
                serde_json::from_str::<Option<Envelope>>(&line).map_err(|_| "invalid")?
            else {
                return Ok(());
            };
            if envelope.thread != thread || envelope.to != self.bot || envelope.id.is_nil() {
                return Err("wrong_target");
            }
            let request = envelope.id;
            if Instant::now() >= self.deadline {
                return Err("timeout");
            }
            let receipt: Receipt<Accepted> =
                serde_json::from_value(person(person::Command::Send { envelope })?)
                    .map_err(|_| "receipt")?;
            let accepted = receipt.answer;
            thread = Some(accepted.thread);
            println!("KORU_ENGINE_ACCEPTED sequence={}", accepted.sequence);
            loop {
                if self.cancelled()? {
                    return Ok(());
                }
                if Instant::now() >= self.deadline {
                    return Err("timeout");
                }
                let messages: Vec<Message> =
                    serde_json::from_value(person(person::Command::Read {
                        query: Query::History {
                            thread: accepted.thread,
                            after: accepted.sequence,
                        },
                    })?)
                    .map_err(|_| "history")?;
                if let Some(reply) = messages.iter().find(|m| {
                    m.kind == "words"
                        && m.sender == self.bot.to_string()
                        && m.content.in_reply_to == Some(accepted.message)
                }) {
                    if reply.content.body.trim().is_empty() || reply.content.body.len() > 65536 {
                        return Err("invalid_answer");
                    }
                    let payload = json!({"request":request,"thread":accepted.thread,"sequence":reply.sequence,
                        "bot":self.bot,"answer":reply.content.body}).to_string();
                    let signature = self.key.sign(payload.as_bytes()).to_bytes().to_vec();
                    println!("KORU_ENGINE_PUBLISHED sequence={}", reply.sequence);
                    writeln!(
                        self.stream.get_mut(),
                        "{}",
                        json!({"published":{"payload":payload,"signature":signature}})
                    )
                    .map_err(|_| "closed_pipe")?;
                    break;
                }
                if messages
                    .iter()
                    .any(|m| matches!(m.kind.as_str(), "setup_note" | "notice" | "failure"))
                {
                    return Err("turn_refused");
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }

    pub fn run(mut self, call: impl Fn(Command) -> Reply) -> &'static str {
        let outcome = self.serve(&call).err().unwrap_or("closed");
        let _ = writeln!(self.stream.get_mut(), "{}", json!({"end":outcome}));
        outcome
    }
}
