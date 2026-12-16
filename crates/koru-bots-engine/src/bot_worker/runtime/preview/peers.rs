// SPDX-License-Identifier: MPL-2.0
//! Narrow bridge to the existing turn-scoped Koru Door. No guest credential.
use super::*;
use crate::messages::InputMessage;
use serde_json::Value;

pub(super) type Call = Arc<dyn Fn(&[u8]) -> Option<Value> + Send + Sync>;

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

pub(super) struct SendRequest {
    source: Uuid,
    recipient: String,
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
            recipient: name.trim().trim_start_matches('@').into(),
            body: body.trim().into(),
        })
    }

    fn recipient(&self, call: &Call) -> Option<Uuid> {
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
            .recipient(call)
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
