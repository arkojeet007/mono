// SPDX-License-Identifier: MPL-2.0
//! Translate local logical pixels and winit keys to remote pixels and X keysyms.
use super::{Rect, rfb};
use winit::{
    event::{MouseButton, MouseScrollDelta, WindowEvent},
    keyboard::{Key, NamedKey, PhysicalKey},
    platform::modifier_supplement::KeyEventExtModifierSupplement,
};

#[derive(Default)]
pub(super) struct Input {
    pub viewport: Option<(Rect, f32, f32)>,
    cursor: Option<(f32, f32)>,
    last: (u16, u16),
    buttons: u8,
    keys: Vec<(PhysicalKey, u32)>,
    wheel: f64,
}

impl Input {
    pub(super) fn clipboard_key(&self, event: &WindowEvent) -> Option<char> {
        let WindowEvent::KeyboardInput {
            event,
            is_synthetic: false,
            ..
        } = event
        else {
            return None;
        };
        if !event.state.is_pressed()
            || event.repeat
            || !self.keys.iter().any(|&(_, key)| key == 0xffe3)
            || self
                .keys
                .iter()
                .any(|&(_, key)| !matches!(key, 0xffe1 | 0xffe3))
        {
            return None;
        }
        match keysym(&event.key_without_modifiers())? {
            67 | 99 => Some('c'),
            86 | 118 => Some('v'),
            _ => None,
        }
    }

    fn point(&self) -> Option<(u16, u16)> {
        let (r, w, h) = self.viewport?;
        let (x, y) = self.cursor?;
        if r.w <= 0. || r.h <= 0. || !r.contains(x, y) {
            return None;
        }
        Some((
            ((x - r.x) * w / r.w).min(w - 1.) as u16,
            ((y - r.y) * h / r.h).min(h - 1.) as u16,
        ))
    }

    fn pointer(&mut self, out: &mut Vec<u8>, mask: u8) {
        let (x, y) = self.last;
        let _ = rfb::pointer(out, mask, x, y);
    }

    pub(super) fn release(&mut self, out: &mut Vec<u8>) {
        for (_, key) in self.keys.drain(..).rev() {
            let _ = rfb::key(out, false, key);
        }
        if self.buttons != 0 {
            self.buttons = 0;
            self.pointer(out, 0);
        }
        self.cursor = None;
        self.wheel = 0.;
    }

    pub(super) fn event(&mut self, event: &WindowEvent, scale: f64, out: &mut Vec<u8>) {
        match event {
            WindowEvent::Focused(false) => self.release(out),
            WindowEvent::CursorMoved { position, .. } => {
                let p = position.to_logical::<f32>(scale);
                self.cursor = Some((p.x, p.y));
                if let Some(pos) = self.point() {
                    if self.last != pos {
                        self.last = pos;
                        self.pointer(out, self.buttons);
                    }
                }
            }
            WindowEvent::CursorLeft { .. } => self.cursor = None,
            WindowEvent::MouseInput { state, button, .. } => {
                let bit = match button {
                    MouseButton::Left => 1,
                    MouseButton::Middle => 2,
                    MouseButton::Right => 4,
                    _ => return,
                };
                if state.is_pressed() {
                    let Some(pos) = self.point() else {
                        return;
                    };
                    self.last = pos;
                    self.buttons |= bit;
                } else if self.buttons & bit != 0 {
                    self.buttons &= !bit;
                } else {
                    return;
                }
                self.pointer(out, self.buttons);
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let Some(pos) = self.point() else {
                    return;
                };
                self.last = pos;
                self.wheel += match delta {
                    MouseScrollDelta::LineDelta(_, y) => *y as f64,
                    MouseScrollDelta::PixelDelta(p) => p.y / (scale * 40.),
                };
                let bit = if self.wheel > 0. { 8 } else { 16 };
                for _ in 0..(self.wheel.abs() as usize).min(16) {
                    self.pointer(out, self.buttons | bit);
                    self.pointer(out, self.buttons);
                }
                self.wheel = self.wheel.fract();
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } => {
                let at = self.keys.iter().position(|(k, _)| *k == event.physical_key);
                if event.state.is_pressed() {
                    let key = if let Some(i) = at {
                        self.keys[i].1
                    } else {
                        let Some(sym) = keysym(&event.logical_key)
                            .or_else(|| keysym(&event.key_without_modifiers()))
                        else {
                            return;
                        };
                        self.keys.push((event.physical_key, sym));
                        sym
                    };
                    let _ = rfb::key(out, true, key);
                } else if let Some(i) = at {
                    let _ = rfb::key(out, false, self.keys.remove(i).1);
                }
            }
            _ => {}
        }
    }
}

fn keysym(key: &Key) -> Option<u32> {
    use NamedKey::*;
    Some(match key {
        Key::Character(s) => {
            let mut chars = s.chars();
            let ch = chars.next()?;
            if ch.is_control() || chars.next().is_some() {
                return None;
            }
            if ch as u32 <= 255 {
                ch as u32
            } else {
                0x01000000 | ch as u32
            }
        }
        Key::Named(k) => match k {
            Enter => 0xff0d,
            Tab => 0xff09,
            Backspace => 0xff08,
            Escape => 0xff1b,
            Space => 32,
            Delete => 0xffff,
            Home => 0xff50,
            ArrowLeft => 0xff51,
            ArrowUp => 0xff52,
            ArrowRight => 0xff53,
            ArrowDown => 0xff54,
            PageUp => 0xff55,
            PageDown => 0xff56,
            End => 0xff57,
            Insert => 0xff63,
            Shift => 0xffe1,
            Control => 0xffe3,
            CapsLock => 0xffe5,
            Alt => 0xffe9,
            AltGraph => 0xfe03,
            Super | Meta => 0xffeb,
            F1 => 0xffbe,
            F2 => 0xffbf,
            F3 => 0xffc0,
            F4 => 0xffc1,
            F5 => 0xffc2,
            F6 => 0xffc3,
            F7 => 0xffc4,
            F8 => 0xffc5,
            F9 => 0xffc6,
            F10 => 0xffc7,
            F11 => 0xffc8,
            F12 => 0xffc9,
            _ => return None,
        },
        _ => return None,
    })
}

#[cfg(test)]
mod tests;
