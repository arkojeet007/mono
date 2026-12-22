// SPDX-License-Identifier: MPL-2.0
//! Narrow bridge to the existing turn-scoped Koru Door. No guest credential.
use super::*;
use crate::messages::InputMessage;
use serde_json::Value;

pub(crate) type Call = Arc<dyn Fn(&[u8]) -> Option<Value> + Send + Sync>;

fn id(value: &Value) -> Option<Uuid> {
    let text = value.as_str()?;
    Uuid::parse_str(text)
        .ok()
        .filter(|id| !id.is_nil() && id.to_string() == text)
}

fn peer(m: &InputMessage, bot: Uuid, thread: Uuid) -> bool {
    let Some(sender) = id(&json!(m.sender)) else {
        return false;
    };
    let [r] = m.content.references.as_slice() else {
        return false;
    };
    let Some(origin) = id(&r["thread"]) else {
        return false;
    };
    if sender == bot
        || m.truncated
        || m.routine_context.is_some()
        || !m.content.attachments.is_empty()
        || m.content.body.trim().is_empty()
    {
        return false;
    }
    match r["kind"].as_str() {
        Some("origin") => id(&r["message"]).is_some_and(|source| {
            *r == json!({"kind":"origin","thread":origin,"message":source})
                && m.content.in_reply_to == (origin == thread).then_some(source)
        }),
        Some("reply") => {
            m.content.in_reply_to.is_some_and(|id| !id.is_nil())
                && *r == json!({"kind":"reply","thread":origin})
        }
        _ => false,
    }
}

pub(super) fn skip_context(m: &InputMessage, bot: Uuid, thread: Uuid) -> bool {
    if peer(m, bot, thread) {
        return true;
    }
    let [r] = m.content.references.as_slice() else {
        return false;
    };
    m.sender == bot.to_string()
        && !m.truncated
        && m.routine_context.is_none()
        && m.content.attachments.is_empty()
        && m.content.body.is_empty()
        && (id(&r["thread"]).is_some_and(|side| side != thread && (*r == json!({"thread":side})
            || matches!((id(&r["occurrence"]), id(&r["reply"])), (Some(occurrence), Some(reply))
                if m.content.in_reply_to.is_none() && *r == json!({"thread":side,"ref_kind":"routine",
                    "occurrence":occurrence,"reply":reply,"kind":"routine_result"}))))
            || r["notice"] == "bot_chain_limit")
}

pub(crate) fn packet(d: &Delivery, bot: Uuid, thread: Uuid) -> Option<Value> {
    let [m] = d.work.as_slice() else { return None };
    if !peer(m, bot, thread) || d.uncertain || !d.resume_accepted.is_empty()
        || m.content.body.chars().count() > 16000
        || (d.continuation && !d.context.iter().any(|c| c.sender == bot.to_string()
            && c.sequence > m.sequence && c.content.body.is_empty()
            && matches!(c.content.references.as_slice(), [r] if r["notice"] == "session_setup_failed"))) {
        return None;
    }
    let value = json!({"turn":d.turn.id,"text":m.content.body,"history":[],"peer":true});
    (value.to_string().len() <= 65536).then_some(value)
}

/// Room turns use a fresh peer session, even on guests with a persistent
/// main chat. Only the public Room transcript travels, never owner commands,
/// tool receipts, private history or credentials.
pub(crate) fn room_packet(d: &Delivery, bot: Uuid, owner: Uuid, thread: Uuid) -> Option<Value> {
    let first = d.work.first()?;
    if d.uncertain || !d.resume_accepted.is_empty() {
        return None;
    }
    let person = format!("person:{owner}");
    let assistant = bot.to_string();
    let mut retryable = false;
    let mut history = Vec::new();
    let mut pending = Vec::new();
    for (index, m) in d.context.iter().chain(&d.work).enumerate() {
        let context = index < d.context.len();
        if m.truncated || m.routine_context.is_some() || !m.content.attachments.is_empty() {
            if context {
                continue;
            }
            return None;
        }
        let refs = m.content.references.as_slice();
        if context && m.content.body.is_empty() {
            retryable |= m.sender == assistant
                && m.sequence > first.sequence
                && matches!(refs, [r] if r["notice"] == "session_setup_failed");
            continue;
        }
        let mut task = None;
        let role = if m.sender == person && refs.is_empty() {
            "User"
        } else {
            let sender = id(&json!(m.sender))?;
            match refs {
                [r] if r["kind"] == "reply" && id(&r["thread"]) == Some(thread) => {
                    if !context {
                        task = Some(r.get("follow_ups")?.get(bot.to_string())?.as_str()?);
                        if sender == bot {
                            return None;
                        }
                    }
                }
                [r] if id(&r["to"]).is_some_and(|to| {
                    (context || to == bot && sender != bot)
                        && (*r == json!({"kind":"room_handoff","to":to})
                            || r["follow_up"].as_str().is_some_and(|s| {
                                *r == json!({"kind":"room_handoff","to":to,"follow_up":s})
                            }))
                }) => {}
                _ => return None,
            }
            if sender == bot { "You" } else { "Another bot" }
        };
        if m.content.body.trim().is_empty() {
            return None;
        }
        // Addressing was settled by the engine. Do not teach a text-only
        // Room peer to imitate the stored recipient links in its answer.
        let mut body = koru_ai_core::render_prompt_text(&m.content.body);
        if let Some(task) = task {
            body = format!(
                "Another Bot answered your Room request:\n{body}\n\nComplete the follow-up using that answer: {task}"
            );
        }
        if context {
            history.push(format!("{role}: {body}\n"));
        } else {
            pending.push(body);
        }
    }
    if d.continuation && !retryable {
        return None;
    }
    // Keep the latest whole messages that fit alongside the entire request.
    let request = pending.join("\n\n");
    let capabilities = "Reply as yourself in this Room. A message addressed to you by another Bot is a request for you to answer here. Prose cannot send a message. If the user wants to hand off, show the command Message NAME: TEXT with a Room member's name.\n\n";
    let prefix = "Room history:\n";
    let separator = "\nNew request:\n";
    let mut budget = 16000usize
        .checked_sub(capabilities.len() + request.chars().count())?
        .saturating_sub(prefix.len() + separator.len());
    let mut recent = Vec::new();
    for line in history.iter().rev() {
        let Some(left) = budget.checked_sub(line.chars().count()) else {
            break;
        };
        recent.push(line.as_str());
        budget = left;
    }
    let text = if recent.is_empty() {
        format!("{capabilities}{request}")
    } else {
        recent.reverse();
        format!(
            "{capabilities}{prefix}{}{separator}{request}",
            recent.concat()
        )
    };
    let value = json!({"turn":d.turn.id,"text":text,"history":[],"peer":true});
    (value.to_string().len() <= 65536).then_some(value)
}

pub(crate) struct SendRequest {
    source: Uuid,
    recipient: String,
    follow_up: Option<String>,
    body: String,
}

impl SendRequest {
    // Called only after project has validated the owner and the main chat.
    pub(super) fn parse(d: &Delivery) -> Option<Self> {
        let [m] = d.work.as_slice() else { return None };
        let input = m.content.body.trim();
        let lower = input.to_ascii_lowercase();
        let (name, body) = if lower.starts_with("message ") {
            input[8..].split_once(": ")?
        } else {
            let prefix = [
                "say hi to ",
                "can you say hi to ",
                "say hello to ",
                "can you say hello to ",
            ]
            .into_iter()
            .find(|p| lower.starts_with(p))?;
            (
                input[prefix.len()..].trim_end_matches(['?', '.', '!']),
                "Hi!",
            )
        };
        Some(Self {
            source: m.id,
            follow_up: None,
            recipient: name.trim().trim_start_matches('@').into(),
            body: body.trim().into(),
        })
    }

    /// Only a new, explicit instruction from the owner can create a Room
    /// handoff. Never parse history, generated text, retries or another Bot's
    /// delivery. The composer chip, when present, addresses this sender.
    pub(crate) fn room(d: &Delivery, bot: Uuid, owner: Uuid) -> Option<Self> {
        let [m] = d.work.as_slice() else { return None };
        if d.uncertain
            || d.continuation
            || !d.resume_accepted.is_empty()
            || m.sender != format!("person:{owner}")
            || m.truncated
            || m.routine_context.is_some()
            || !m.content.references.is_empty()
            || !m.content.attachments.is_empty()
            || m.content.in_reply_to.is_some()
        {
            return None;
        }
        let mut input = m.content.body.trim();
        if input.starts_with("[[koru://bot/") {
            let (chip, rest) = input.split_once("]]")?;
            if koru_ai_core::prompt_links::mentioned_bots(&format!("{chip}]]")) != [bot] {
                return None;
            }
            input = rest.trim_start_matches([',', ':', ' ']);
        }
        if input.contains("[[koru://bot/") {
            return None;
        }
        let strip = |s: &str, prefix: &str| {
            s.get(..prefix.len())
                .is_some_and(|v| v.eq_ignore_ascii_case(prefix))
        };
        for prefix in ["can you ", "could you ", "would you "] {
            if strip(input, prefix) {
                input = input[prefix.len()..].trim_start();
                break;
            }
        }
        if strip(input, "please ") {
            input = input[7..].trim_start();
        }
        let (name, body) = if strip(input, "message ") {
            input[8..].split_once(": ")?
        } else if strip(input, "send a message to ") {
            let rest = &input["send a message to ".len()..];
            if let Some((name, ask)) = rest.split_once(", ")
                && strip(ask, "asking ")
            {
                let lead = [
                    "asking him to ",
                    "asking her to ",
                    "asking them to ",
                    "asking to ",
                ]
                .into_iter()
                .find(|p| strip(ask, p))?;
                (name, &ask[lead.len()..])
            } else {
                rest.split_once(": ")?
            }
        } else if strip(input, "ask ") {
            let pos = input[4..].to_ascii_lowercase().find(" to ")? + 4;
            (&input[4..pos], &input[pos + 4..])
        } else {
            return None;
        };
        let lower = body.to_ascii_lowercase();
        let continuation = [" and then you ", " and you ", " and then "]
            .iter()
            .filter_map(|sep| lower.find(sep).map(|at| (at, sep.len())))
            .find(|(at, len)| {
                [
                    "rank ",
                    "rate ",
                    "summarize ",
                    "compare ",
                    "review ",
                    "evaluate ",
                    "score ",
                    "explain ",
                ]
                .iter()
                .any(|verb| lower[at + len..].starts_with(verb))
            });
        let (body, follow_up) = match continuation.filter(|_| strip(input, "ask ")) {
            Some((at, len)) => (
                &body[..at],
                Some(body[at + len..].trim_end_matches('?').to_owned()),
            ),
            None => (body, None),
        };
        let name = name.trim().trim_start_matches('@');
        if name.is_empty() || name.contains(['\n', '\r']) || body.trim().is_empty() {
            return None;
        }
        Some(Self {
            source: m.id,
            recipient: name.into(),
            follow_up,
            body: body.trim().into(),
        })
    }

    pub(crate) fn handoff(&self, call: &Call, bot: Uuid, room: Uuid) -> (bool, &'static str) {
        let Some(to) = self.recipient(call, true).filter(|id| *id != bot) else {
            return (
                false,
                "I couldn’t find one active Room member with that name. Check the member list and try again.",
            );
        };
        let mut request = json!({"name":"handoff_in_room","arguments":{
            "request_id":Uuid::new_v5(&self.source,b"koru/handoff_in_room"),
            "to":to,"body":format!("@{}, {}",self.recipient,self.body)}});
        if let Some(task) = &self.follow_up {
            request["arguments"]["follow_up"] = json!(task);
        }
        match call(request.to_string().as_bytes()) {
            Some(r)
                if id(&r["message"]).is_some()
                    && id(&r["thread"]) == Some(room)
                    && id(&r["to"]) == Some(to) =>
            {
                (true, "I passed that request along in this Room.")
            }
            _ => (
                false,
                "I couldn’t confirm the handoff. Check the Room before trying again.",
            ),
        }
    }

    fn recipient(&self, call: &Call, room_only: bool) -> Option<Uuid> {
        let name = self.recipient.as_str();
        if name.is_empty() || name.contains(['\n', '\r']) {
            return None;
        }
        let mention = if name.starts_with("[[") {
            let (key, _) = name
                .strip_prefix("[[koru://bot/")?
                .strip_suffix("]]")?
                .split_once('#')?;
            if name.matches("[[").count() != 1 || name.matches("]]").count() != 1 {
                return None;
            }
            Some(id(&json!(key))?)
        } else {
            None
        };
        let mut found = None;
        let mut args = json!({});
        for _ in 0..64 {
            let page =
                call(&serde_json::to_vec(&json!({"name":"list_bots","arguments":args})).ok()?)?;
            for item in page["items"].as_array()? {
                if room_only && item["room_member"] != true {
                    continue;
                }
                let key = id(&item["id"])?;
                if match mention {
                    Some(target) => target == key,
                    None => item["name"].as_str()?.to_lowercase() == name.to_lowercase(),
                } {
                    if found.is_some() {
                        return None;
                    }
                    found = Some(key);
                }
            }
            if page.get("next")?.is_null() {
                return found;
            }
            args = json!({"after":id(&page["next"])?});
        }
        None
    }

    pub(super) fn send(&self, call: &Call, bot: Uuid) -> (bool, &'static str) {
        let Some(to) = self
            .recipient(call, false)
            .filter(|to| *to != bot && !self.body.is_empty())
        else {
            return (
                false,
                "I couldn’t identify one available Bot. Mention the Bot and include a message.",
            );
        };
        let command = Uuid::new_v5(&self.source, b"koru/message_bot");
        let request = json!({"name":"message_bot","arguments":{
            "id":command,"source_message":self.source,"to":to,"body":self.body}});
        match call(request.to_string().as_bytes()) {
            Some(r)
                if r["status"] == "accepted"
                    && id(&r["message"]).is_some()
                    && id(&r["thread"]).is_some() =>
            {
                (true, "Message sent. I’ll share the reply when it arrives.")
            }
            Some(r) if r["status"] == "refused" => (
                false,
                "Koru declined the message. Check the Bot conversation.",
            ),
            _ => (
                false,
                "I couldn’t confirm delivery. Check the Bot conversation before trying again.",
            ),
        }
    }
}
