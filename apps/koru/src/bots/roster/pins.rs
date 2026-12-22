// SPDX-License-Identifier: MPL-2.0
//! The main and detached rosters share one workspace order on the UI thread.
use super::*;
use koru_ai_core::ChatId;
use std::{cell::RefCell, collections::HashMap};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Pin {
    Bot(BotId),
    Room(ChatId),
}
impl Pin {
    pub(super) fn key(self) -> Key {
        match self {
            Self::Bot(b) => row_key(b),
            Self::Room(c) => inbox::room_key(c.as_uuid()),
        }
    }
    fn encode(self) -> String {
        match self {
            Self::Bot(b) => format!("b{}", b.as_uuid()),
            Self::Room(c) => format!("r{}", c.as_uuid()),
        }
    }
    fn decode(s: &str) -> Option<Self> {
        let (kind, id) = s.split_at_checked(1)?;
        let id = Uuid::parse_str(id).ok().filter(|u| !u.is_nil())?;
        match kind {
            "b" => Some(Self::Bot(BotId::from_uuid(id))),
            "r" => Some(Self::Room(ChatId::from_uuid(id))),
            _ => None,
        }
    }
}

thread_local! {
    static PINS: RefCell<HashMap<WorkspaceId,Vec<Pin>>> = RefCell::default();
}
pub(crate) fn restore(saved: &[(koru_core::WorkspaceId, String)]) {
    PINS.with_borrow_mut(|all| {
        for (ws, value) in saved {
            all.entry(WorkspaceId::from_uuid(ws.as_uuid()))
                .or_insert_with(|| {
                    let mut seen = std::collections::HashSet::new();
                    value
                        .split(',')
                        .filter_map(Pin::decode)
                        .filter(|p| seen.insert(*p))
                        .collect()
                });
        }
    });
}
pub(crate) fn capture(
    saved: &mut Vec<(koru_core::WorkspaceId, String)>,
    ws: koru_core::WorkspaceId,
) {
    PINS.with_borrow(|all| {
        if let Some(pins) = all.get(&WorkspaceId::from_uuid(ws.as_uuid())) {
            saved.retain(|(id, _)| *id != ws);
            if !pins.is_empty() {
                saved.push((
                    ws,
                    pins.iter()
                        .copied()
                        .map(Pin::encode)
                        .collect::<Vec<_>>()
                        .join(","),
                ));
            }
        }
    });
}
impl BotsRoster {
    pub(super) fn pins(&self) -> Vec<Pin> {
        self.workspace
            .and_then(|ws| PINS.with_borrow(|m| m.get(&ws).cloned()))
            .unwrap_or_default()
    }
    pub(crate) fn pin_actions(&self, pin: Pin) -> Vec<Words> {
        if self.workspace.is_none() {
            return vec![];
        }
        let pins = self.visible_pins();
        if let Some(i) = pins.iter().position(|p| *p == pin) {
            let mut out = vec![Words::ChatsUnpin];
            if i > 0 {
                out.push(Words::ChatPinUp)
            }
            if i + 1 < pins.len() {
                out.push(Words::ChatPinDown)
            }
            out
        } else if self.pins().contains(&pin) {
            vec![Words::ChatsUnpin]
        } else {
            vec![Words::ChatsPin]
        }
    }
    pub(crate) fn change_pin(&mut self, pin: Pin, word: Words) -> bool {
        if !self.pin_actions(pin).contains(&word) {
            return false;
        }
        let mut pins = self.pins();
        match word {
            Words::ChatsPin => pins.push(pin),
            Words::ChatsUnpin => pins.retain(|&p| p != pin),
            Words::ChatPinUp | Words::ChatPinDown => {
                let shown = self.visible_pins();
                let Some(i) = shown.iter().position(|&p| p == pin) else {
                    return false;
                };
                let j = if word == Words::ChatPinUp {
                    i - 1
                } else {
                    i + 1
                };
                pins = self.reordered(pin, shown[j], i < j);
            }
            _ => return false,
        }
        self.save_pins(pins)
    }
    pub(super) fn reordered(&self, pin: Pin, target: Pin, after: bool) -> Vec<Pin> {
        let mut pins = self.pins();
        let mut visible = self.visible_pins();
        if target == pin || !visible.contains(&pin) || !visible.contains(&target) {
            return pins;
        }
        visible.retain(|&p| p != pin);
        let Some(i) = visible.iter().position(|&p| p == target) else {
            return pins;
        };
        visible.insert(i + usize::from(after), pin);
        let mut order = visible.iter();
        for p in &mut pins {
            if visible.contains(p) {
                *p = *order.next().unwrap()
            }
        }
        pins
    }
    pub(super) fn save_pins(&mut self, pins: Vec<Pin>) -> bool {
        let Some(ws) = self.workspace else {
            return false;
        };
        PINS.with_borrow_mut(|m| m.insert(ws, pins));
        self.keep_focus();
        self.reveal_owed = true;
        true
    }
}
