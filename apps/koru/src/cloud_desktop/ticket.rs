// SPDX-License-Identifier: MPL-2.0
//! One-use local viewer ticket, shared with the offline framebuffer probe.
pub(super) struct Ticket {
    pub(super) port: u16,
    pub(super) nonce: [u8; 32],
    pub(super) password: [u8; 8],
    name: String,
    pub(super) avatar: Option<u8>,
}

impl Ticket {
    pub(super) fn title(&self) -> String {
        format!("{}’s computer", self.name)
    }
}

pub(super) fn ticket(line: &str) -> Option<Ticket> {
    let mut fields = line.strip_prefix("rfb1 ")?.split(' ');
    let port = fields.next()?.parse::<u16>().ok()?;
    let token = fields.next()?;
    let password = fields.next()?.as_bytes();
    let name = if let Some(encoded) = fields.next() {
        if encoded.is_empty()
            || encoded.len() > 768
            || encoded.len() % 2 != 0
            || !encoded.is_ascii()
        {
            return None;
        }
        let bytes = (0..encoded.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&encoded[i..i + 2], 16))
            .collect::<Result<Vec<_>, _>>()
            .ok()?;
        let name = String::from_utf8(bytes).ok()?;
        if name.chars().any(char::is_control) || name.trim().is_empty() {
            return None;
        }
        name
    } else {
        "Bot".into()
    };
    // Earlier operators only send a name or omit both display fields.
    let avatar = if let Some(index) = fields.next() {
        if index.len() > 3 || !index.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        Some(index.parse().ok()?)
    } else {
        None
    };
    if fields.next().is_some()
        || port < 1024
        || token.len() != 64
        || !token
            .bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        || !password
            .iter()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
    {
        return None;
    }
    let mut nonce = [0; 32];
    for (i, v) in nonce.iter_mut().enumerate() {
        *v = u8::from_str_radix(&token[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(Ticket {
        port,
        name,
        avatar,
        nonce,
        password: password.try_into().ok()?,
    })
}
