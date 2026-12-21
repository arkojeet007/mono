// SPDX-License-Identifier: MPL-2.0

use alacritty_terminal::term::Term;
use alacritty_terminal::vte::ansi;

use crate::MAX_OSC_BYTES;
use crate::event::{EmulatorEvent, Listener, TerminalProgress};

const MAX_PROGRESS_OSC_BYTES: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct OscPrefix {
    bytes: [u8; MAX_PROGRESS_OSC_BYTES],
    len: usize,
    overflowed: bool,
}

impl Default for OscPrefix {
    fn default() -> Self {
        Self {
            bytes: [0; MAX_PROGRESS_OSC_BYTES],
            len: 0,
            overflowed: false,
        }
    }
}

impl OscPrefix {
    fn push_slice(&mut self, slice: &[u8]) {
        if self.overflowed {
            return;
        }
        let remaining = MAX_PROGRESS_OSC_BYTES - self.len;
        if slice.len() > remaining {
            self.overflowed = true;
            return;
        }
        self.bytes[self.len..self.len + slice.len()].copy_from_slice(slice);
        self.len += slice.len();
    }

    fn parse_progress(&self) -> Option<TerminalProgress> {
        if self.overflowed {
            return None;
        }
        parse_osc_progress(&self.bytes[..self.len])
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum State {
    #[default]
    Ground,
    Escape,
    Osc {
        forwarded: usize,
        prefix: OscPrefix,
    },
    OscEscape {
        prefix: OscPrefix,
    },
}

/// Streaming guard around VTE's growable `std` OSC buffer.
///
/// Ordinary output is passed in contiguous slices. Only an OSC payload beyond
/// the fixed budget is dropped, while its terminator is still forwarded so
/// parser state recovers across arbitrary PTY read boundaries. Standard
/// `OSC 9;4` progress sequences are also recognized inline with zero heap
/// allocation.
pub(crate) struct BoundedProcessor {
    inner: ansi::Processor,
    state: State,
}

impl Default for BoundedProcessor {
    fn default() -> Self {
        Self {
            inner: ansi::Processor::new(),
            state: State::Ground,
        }
    }
}

impl BoundedProcessor {
    pub(crate) fn advance(&mut self, term: &mut Term<Listener>, listener: &Listener, bytes: &[u8]) {
        let mut offset = 0;
        while offset < bytes.len() {
            match self.state {
                State::Ground => {
                    let end = bytes[offset..]
                        .iter()
                        .position(|byte| *byte == 0x1b)
                        .map_or(bytes.len(), |position| offset + position + 1);
                    self.inner.advance(term, &bytes[offset..end]);
                    if bytes[end.saturating_sub(1)] == 0x1b {
                        self.state = State::Escape;
                    }
                    offset = end;
                }
                State::Escape => {
                    let byte = bytes[offset];
                    self.inner.advance(term, std::slice::from_ref(&byte));
                    self.state = match byte {
                        b']' => State::Osc {
                            forwarded: 0,
                            prefix: OscPrefix::default(),
                        },
                        0x1b => State::Escape,
                        _ => State::Ground,
                    };
                    offset += 1;
                }
                State::Osc {
                    forwarded,
                    mut prefix,
                } => {
                    let tail = &bytes[offset..];
                    let terminator = tail
                        .iter()
                        .position(|byte| matches!(*byte, 0x07 | 0x18 | 0x1a | 0x1b));
                    let payload_end = terminator.map_or(bytes.len(), |position| offset + position);
                    prefix.push_slice(&bytes[offset..payload_end]);
                    let allowed = MAX_OSC_BYTES.saturating_sub(forwarded);
                    let pass_end = payload_end.min(offset + allowed);
                    if pass_end > offset {
                        self.inner.advance(term, &bytes[offset..pass_end]);
                    }
                    let passed = pass_end - offset;
                    offset = payload_end;
                    self.state = State::Osc {
                        forwarded: forwarded + passed,
                        prefix,
                    };

                    if terminator.is_some() {
                        let byte = bytes[offset];
                        self.inner.advance(term, std::slice::from_ref(&byte));
                        self.state = match byte {
                            0x07 => {
                                if let Some(progress) = prefix.parse_progress() {
                                    listener.push(EmulatorEvent::ProgressChanged(progress));
                                }
                                State::Ground
                            }
                            0x1b => State::OscEscape { prefix },
                            _ => State::Ground,
                        };
                        offset += 1;
                    }
                }
                State::OscEscape { prefix } => {
                    let byte = bytes[offset];
                    self.inner.advance(term, std::slice::from_ref(&byte));
                    self.state = match byte {
                        b'\\' => {
                            if let Some(progress) = prefix.parse_progress() {
                                listener.push(EmulatorEvent::ProgressChanged(progress));
                            }
                            State::Ground
                        }
                        b']' => State::Osc {
                            forwarded: 0,
                            prefix: OscPrefix::default(),
                        },
                        0x1b => State::Escape,
                        _ => State::Ground,
                    };
                    offset += 1;
                }
            }
        }
    }
}

fn parse_osc_progress(payload: &[u8]) -> Option<TerminalProgress> {
    let rest = payload.strip_prefix(b"9;4;")?;
    let mut parts = rest.split(|byte| *byte == b';');
    let state = parts.next()?;
    let progress = match state {
        b"0" => TerminalProgress::Clear,
        b"1" | b"3" => TerminalProgress::Active,
        b"2" | b"4" => TerminalProgress::Attention,
        _ => return None,
    };
    if let Some(value) = parts.next()
        && !value.is_empty()
        && !value.iter().all(u8::is_ascii_digit)
    {
        return None;
    }
    if parts.next().is_some() {
        return None;
    }
    Some(progress)
}
