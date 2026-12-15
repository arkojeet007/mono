// SPDX-License-Identifier: MPL-2.0
//! RFB Extended Clipboard. A peer can announce text, never request Windows data.
//! Copy accepts one reply to a fresh user gesture. Paste pushes a single snapshot.
use flate2::{Compression, Decompress, FlushDecompress, Status, write::ZlibEncoder};
use std::{
    io::Write,
    time::{Duration, Instant},
};

const TEXT: u32 = 1;
const CAPS: u32 = 1 << 24;
const REQUEST: u32 = 1 << 25;
const NOTIFY: u32 = 1 << 27;
const PROVIDE: u32 = 1 << 28;
const LIMIT: usize = 65536;

#[derive(Default)]
pub(super) struct Transfer {
    supported: bool,
    pending: Option<CopyRequest>,
}

struct CopyRequest {
    started: Instant,
    sequence: u32,
    requested: bool,
}

fn packet(out: &mut Vec<u8>, flags: u32, payload: &[u8]) {
    out.extend([6, 0, 0, 0]);
    out.extend((-(4 + payload.len() as i32)).to_be_bytes());
    out.extend(flags.to_be_bytes());
    out.extend(payload);
}

fn decode(payload: &[u8]) -> Option<String> {
    // TigerVNC 1.12 uses Z_SYNC_FLUSH and omits the final zlib trailer.
    // Bound expansion before decoding, including the four-byte size.
    let mut data = vec![0; LIMIT + 5];
    let mut decoder = Decompress::new(true);
    let status = decoder
        .decompress(payload, &mut data, FlushDecompress::Sync)
        .ok()?;
    if decoder.total_in() != payload.len() as u64
        || !(status == Status::StreamEnd
            || (status == Status::Ok && payload.ends_with(&[0, 0, 255, 255])))
    {
        return None;
    }
    data.truncate(decoder.total_out() as usize);
    let (size, bytes) = data.split_at_checked(4)?;
    if bytes.len() > LIMIT || u32::from_be_bytes(size.try_into().ok()?) as usize != bytes.len() {
        return None;
    }
    let text = std::str::from_utf8(bytes.strip_suffix(&[0])?).ok()?;
    if text.is_empty() || text.contains('\0') {
        return None;
    }
    Some(text.replace("\r\n", "\n").replace('\n', "\r\n"))
}

impl Transfer {
    pub(super) fn cancel(&mut self) {
        self.pending = None;
    }

    pub(super) fn copy(&mut self, sequence: u32) {
        self.pending = self.supported.then(|| CopyRequest {
            started: Instant::now(),
            sequence,
            requested: false,
        });
    }

    pub(super) fn supported(&self) -> bool {
        self.supported
    }

    pub(super) fn paste(text: &str, out: &mut Vec<u8>) -> bool {
        if text.is_empty() || text.len() >= LIMIT || text.contains('\0') {
            return false;
        }
        let text = text.replace("\r\n", "\n").replace('\n', "\r\n");
        if text.len() >= LIMIT {
            return false;
        }
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
        let size = (text.len() as u32 + 1).to_be_bytes();
        if encoder.write_all(&size).is_err()
            || encoder.write_all(text.as_bytes()).is_err()
            || encoder.write_all(&[0]).is_err()
        {
            return false;
        }
        let Ok(data) = encoder.finish() else {
            return false;
        };
        // TigerVNC takes X selection ownership on Notify, then caches Provide.
        // Send both before the V key. Never answer a server-initiated Request.
        packet(out, NOTIFY | TEXT, &[]);
        packet(out, PROVIDE | TEXT, &data);
        true
    }

    pub(super) fn receive(&mut self, body: &[u8], reply: &mut Vec<u8>) -> Option<(u32, String)> {
        let (flags, payload) = body.split_at_checked(4)?;
        let flags = u32::from_be_bytes(flags.try_into().ok()?);
        if flags & CAPS != 0 {
            self.cancel();
            let required = REQUEST | NOTIFY | PROVIDE | TEXT;
            self.supported = flags & required == required
                && payload.len() == 4 * (flags & 0xffff).count_ones() as usize;
            // Zero maximum unsolicited text. Ask for data only on Ctrl+C.
            packet(reply, CAPS | NOTIFY | PROVIDE | REQUEST | TEXT, &[0; 4]);
            return None;
        }
        let copy = self.pending.as_mut()?;
        if copy.started.elapsed() > Duration::from_secs(3) {
            self.cancel();
            return None;
        }
        if flags == NOTIFY | TEXT && payload.is_empty() && !copy.requested {
            copy.requested = true;
            packet(reply, REQUEST | TEXT, &[]);
        } else if flags == PROVIDE | TEXT && copy.requested {
            let sequence = self.pending.take()?.sequence;
            return Some((sequence, decode(payload)?));
        }
        None
    }
}

#[cfg(test)]
mod tests;
